//! A decoder for Zstandard (RFC 8878), for the clusters of qcow2 images that were compressed with it.
//!
//! The data comes from anywhere, so nothing it says is trusted: every length, offset and table is checked, the output
//! can never be larger than the caller allows, and no input makes this panic. It reads what qemu writes (one frame
//! per cluster) and what the `zstd` program makes: raw, run-length and compressed blocks, Huffman-coded literals in
//! one or four streams, predefined, run-length, FSE-compressed and repeated sequence tables, and the content checksum.
//! It does not read dictionaries, which a qcow2 image has nowhere to name.
//!
//! The decoder is written for correctness and brevity, not speed: a bit more than a hundred megabytes a second, which
//! is far more than a copy of a disk to the Mac's own storage needs.

type Res<T> = Result<T, &'static str>;

/// Unpack the first frame of `input`, which may be followed by anything (a qcow2 cluster's last sector is padded).
/// The frame must hold at most `most` bytes.
pub fn decode(input: &[u8], most: usize) -> Res<Vec<u8>> {
    let mut at = 0;
    // Skippable frames may come first.
    loop {
        let magic = u32::from_le_bytes(input.get(at..at + 4).ok_or("cut short")?.try_into().unwrap());
        if magic & 0xffff_fff0 == 0x184d_2a50 {
            let len = u32::from_le_bytes(input.get(at + 4..at + 8).ok_or("cut short")?.try_into().unwrap());
            at = at.checked_add(8 + len as usize).ok_or("cut short")?;
            continue;
        }
        if magic != 0xfd2f_b528 {
            return Err("not a zstd frame");
        }
        break;
    }
    frame(&input[at + 4..], most)
}

/// Bits read from the front, low bits first: for the description of a table.
struct Forward<'a> {
    data: &'a [u8],
    bit: usize,
}

impl Forward<'_> {
    fn take(&mut self, n: u32) -> Res<u64> {
        if self.bit + n as usize > self.data.len() * 8 {
            return Err("cut short");
        }
        let v = window(self.data, self.bit >> 3) >> (self.bit & 7) & ((1 << n) - 1);
        self.bit += n as usize;
        Ok(v)
    }

    fn bytes_used(&self) -> usize {
        self.bit.div_ceil(8)
    }
}

/// Eight bytes from `at` on, as a little-endian number; what is past the end is zeros.
fn window(data: &[u8], at: usize) -> u64 {
    let mut b = [0; 8];
    if at < data.len() {
        let n = (data.len() - at).min(8);
        b[..n].copy_from_slice(&data[at..at + n]);
    }
    u64::from_le_bytes(b)
}

/// Bits read from the back: the last byte has a 1 that marks where the bits start, and they are read downwards.
/// Reading beyond the front gives zeros and makes `left` negative, which the callers that must not go there check.
struct Backward<'a> {
    data: &'a [u8],
    left: i64,
}

impl<'a> Backward<'a> {
    fn new(data: &'a [u8]) -> Res<Backward<'a>> {
        let last = *data.last().ok_or("empty bit stream")?;
        if last == 0 {
            return Err("bit stream without its end mark");
        }
        Ok(Backward { data, left: 8 * (data.len() as i64 - 1) + i64::from(7 - last.leading_zeros()) })
    }

    /// The next `n` bits (at most 32), the first of them the highest, without taking them.
    fn peek(&self, n: u32) -> u64 {
        let pos = self.left - i64::from(n);
        let mask = (1u64 << n) - 1;
        if pos >= 0 {
            window(self.data, (pos >> 3) as usize) >> (pos & 7) & mask
        } else if -pos >= i64::from(n) {
            0
        } else {
            (window(self.data, 0) << -pos) & mask
        }
    }

    fn take(&mut self, n: u32) -> u64 {
        let v = self.peek(n);
        self.left -= i64::from(n);
        v
    }
}

/// One cell of the table a finite-state-entropy code is decoded with.
#[derive(Clone, Copy, Default)]
struct Cell {
    symbol: u8,
    nbits: u8,
    base: u16,
}

#[derive(Clone)]
struct Fse {
    /// The bits of a state: its table has 2^`log` cells.
    log: u32,
    cells: Vec<Cell>,
}

impl Fse {
    /// The table of a code in which every symbol is `symbol`, which takes no bits at all.
    fn run(symbol: u8) -> Fse {
        Fse { log: 0, cells: vec![Cell { symbol, nbits: 0, base: 0 }] }
    }

    /// From the normalized counts of the symbols: -1 is a symbol that is less likely than one in the table.
    fn build(counts: &[i16], log: u32) -> Res<Fse> {
        let size = 1usize << log;
        let mut cells = vec![Cell::default(); size];
        let mut next = [0u16; 64];
        let mut high = size;
        for (s, &c) in counts.iter().enumerate() {
            if c == -1 {
                high = high.checked_sub(1).ok_or("table too full")?;
                cells[high].symbol = s as u8;
                next[s] = 1;
            } else {
                next[s] = c as u16;
            }
        }
        let (step, mask) = ((size >> 1) + (size >> 3) + 3, size - 1);
        let mut pos = 0;
        for (s, &c) in counts.iter().enumerate() {
            for _ in 0..c.max(0) {
                cells[pos].symbol = s as u8;
                pos = (pos + step) & mask;
                while pos >= high {
                    pos = (pos + step) & mask;
                }
            }
        }
        if pos != 0 {
            return Err("table does not fill");
        }
        for cell in &mut cells {
            let n = &mut next[cell.symbol as usize];
            let nbits = log - n.ilog2();
            cell.nbits = nbits as u8;
            cell.base = ((u32::from(*n) << nbits) - size as u32) as u16;
            *n += 1;
        }
        Ok(Fse { log, cells })
    }

    /// Read a table's description from the front of `data`: its table and how many bytes it took.
    fn read(data: &[u8], symbols: usize, most_log: u32) -> Res<(Fse, usize)> {
        let mut r = Forward { data, bit: 0 };
        let log = 5 + r.take(4)? as u32;
        if log > most_log {
            return Err("table too large");
        }
        let (mut remaining, mut threshold, mut nbits) = ((1i32 << log) + 1, 1i32 << log, log + 1);
        let mut counts: Vec<i16> = Vec::new();
        let mut after_zero = false;
        while remaining > 1 {
            if after_zero {
                loop {
                    let n = r.take(2)? as usize;
                    counts.resize(counts.len() + n, 0);
                    if n != 3 {
                        break;
                    }
                    if counts.len() > symbols {
                        return Err("too many symbols");
                    }
                }
            }
            if counts.len() >= symbols {
                return Err("too many symbols");
            }
            let max = 2 * threshold - 1 - remaining;
            let low = r.take(nbits - 1)? as i32;
            let mut count = low;
            if low >= max {
                count = low | (r.take(1)? as i32) << (nbits - 1);
                if count >= threshold {
                    count -= max;
                }
            }
            count -= 1;
            remaining -= count.abs();
            if remaining < 1 {
                return Err("counts add up to too much");
            }
            counts.push(count as i16);
            after_zero = count == 0;
            while remaining < threshold {
                nbits -= 1;
                threshold >>= 1;
            }
        }
        Ok((Fse::build(&counts, log)?, r.bytes_used()))
    }
}

const LITERAL_LENGTHS: [i16; 36] =
    [4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1, -1, -1, -1, -1];
const MATCH_LENGTHS: [i16; 53] = [
    1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
];
const OFFSETS: [i16; 29] = [1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1];

/// How many bits follow, and what they are added to, for each code of a literal length and a match length.
const LITERAL_EXTRA: [(u8, u32); 36] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (0, 4),
    (0, 5),
    (0, 6),
    (0, 7),
    (0, 8),
    (0, 9),
    (0, 10),
    (0, 11),
    (0, 12),
    (0, 13),
    (0, 14),
    (0, 15),
    (1, 16),
    (1, 18),
    (1, 20),
    (1, 22),
    (2, 24),
    (2, 28),
    (3, 32),
    (3, 40),
    (4, 48),
    (6, 64),
    (7, 128),
    (8, 256),
    (9, 512),
    (10, 1024),
    (11, 2048),
    (12, 4096),
    (13, 8192),
    (14, 16384),
    (15, 32768),
    (16, 65536),
];
const MATCH_EXTRA: [(u8, u32); 53] = {
    let mut t = [(0, 0); 53];
    let mut code = 0;
    while code < 32 {
        t[code] = (0, code as u32 + 3);
        code += 1;
    }
    let rest: [(u8, u32); 21] = [
        (1, 35),
        (1, 37),
        (1, 39),
        (1, 41),
        (2, 43),
        (2, 47),
        (3, 51),
        (3, 59),
        (4, 67),
        (4, 83),
        (5, 99),
        (7, 131),
        (8, 259),
        (9, 515),
        (10, 1027),
        (11, 2051),
        (12, 4099),
        (13, 8195),
        (14, 16387),
        (15, 32771),
        (16, 65539),
    ];
    let mut i = 0;
    while i < 21 {
        t[32 + i] = rest[i];
        i += 1;
    }
    t
};

/// A table to decode Huffman codes with: the top `bits` bits of what is read pick a cell.
struct Huffman {
    bits: u32,
    /// The symbol and the length of its code.
    cells: Vec<(u8, u8)>,
}

const MOST_HUFFMAN_BITS: u32 = 11;

impl Huffman {
    /// From the weights of all symbols but the last, whose weight is what makes the codes fill the space.
    fn from_weights(weights: &[u8]) -> Res<Huffman> {
        if weights.len() > 255 || weights.iter().any(|&w| u32::from(w) > MOST_HUFFMAN_BITS) {
            return Err("damaged Huffman weights");
        }
        let sum: u32 = weights.iter().filter(|&&w| w > 0).map(|&w| 1 << (w - 1)).sum();
        if sum == 0 {
            return Err("damaged Huffman weights");
        }
        let bits = sum.ilog2() + 1;
        let rest = (1u32 << bits) - sum;
        if bits > MOST_HUFFMAN_BITS || !rest.is_power_of_two() {
            return Err("damaged Huffman weights");
        }
        let mut weights = weights.to_vec();
        weights.push(rest.ilog2() as u8 + 1);
        let mut cells = Vec::with_capacity(1 << bits);
        for weight in 1..=bits as u8 {
            for (symbol, _) in weights.iter().enumerate().filter(|(_, &w)| w == weight) {
                cells.extend(std::iter::repeat_n(
                    (symbol as u8, (bits + 1 - u32::from(weight)) as u8),
                    1 << (weight - 1),
                ));
            }
        }
        debug_assert_eq!(cells.len(), 1 << bits);
        Ok(Huffman { bits, cells })
    }

    /// Read the description of a table: it and how many bytes it took.
    fn read(data: &[u8]) -> Res<(Huffman, usize)> {
        let header = *data.first().ok_or("cut short")?;
        if header >= 128 {
            let n = usize::from(header - 127);
            let bytes = data.get(1..1 + n.div_ceil(2)).ok_or("cut short")?;
            let weights: Vec<u8> =
                (0..n).map(|i| if i % 2 == 0 { bytes[i / 2] >> 4 } else { bytes[i / 2] & 15 }).collect();
            return Ok((Huffman::from_weights(&weights)?, 1 + bytes.len()));
        }
        let packed = data.get(1..1 + usize::from(header)).ok_or("cut short")?;
        let (fse, used) = Fse::read(packed, 13, 6)?;
        let mut bits = Backward::new(&packed[used..])?;
        let (mut a, mut b) = (bits.take(fse.log) as usize, bits.take(fse.log) as usize);
        if bits.left < 0 {
            return Err("cut short");
        }
        let mut weights = Vec::new();
        // Two states take turns; the stream ends in the middle of a turn, when a state asks for more than is left.
        loop {
            let cell = fse.cells[a];
            weights.push(cell.symbol);
            a = usize::from(cell.base) + bits.take(u32::from(cell.nbits)) as usize;
            if bits.left < 0 {
                weights.push(fse.cells[b].symbol);
                break;
            }
            let cell = fse.cells[b];
            weights.push(cell.symbol);
            b = usize::from(cell.base) + bits.take(u32::from(cell.nbits)) as usize;
            if bits.left < 0 {
                weights.push(fse.cells[a].symbol);
                break;
            }
            if weights.len() > 255 {
                return Err("damaged Huffman weights");
            }
        }
        Ok((Huffman::from_weights(&weights)?, 1 + packed.len()))
    }

    /// `count` symbols from one stream, which has to be used up by them.
    fn stream(&self, data: &[u8], count: usize, out: &mut Vec<u8>) -> Res<()> {
        let mut bits = Backward::new(data)?;
        for _ in 0..count {
            let (symbol, nbits) = self.cells[bits.peek(self.bits) as usize];
            bits.left -= i64::from(nbits);
            if bits.left < 0 {
                return Err("Huffman stream too short");
            }
            out.push(symbol);
        }
        if bits.left != 0 {
            return Err("Huffman stream too long");
        }
        Ok(())
    }
}

/// What carries over from one block to the next, within a frame.
struct State {
    huffman: Option<Huffman>,
    tables: [Option<Fse>; 3],
    repeat: [u64; 3],
}

const BLOCK_MOST: usize = 128 << 10;

fn frame(input: &[u8], most: usize) -> Res<Vec<u8>> {
    let descriptor = *input.first().ok_or("cut short")?;
    let (size_flag, single, checksum, dictionary) =
        (descriptor >> 6, descriptor & 0x20 != 0, descriptor & 4 != 0, descriptor & 3);
    if descriptor & 8 != 0 {
        return Err("reserved bit set");
    }
    let mut at = 1;
    let mut take = |n: usize| -> Res<&[u8]> {
        let bytes = input.get(at..at + n).ok_or("cut short")?;
        at += n;
        Ok(bytes)
    };
    if !single {
        take(1)?;
    }
    if take([0, 1, 2, 4][usize::from(dictionary)])?.iter().any(|&b| b != 0) {
        return Err("needs a dictionary");
    }
    let size_bytes = match size_flag {
        0 => usize::from(single),
        1 => 2,
        2 => 4,
        _ => 8,
    };
    let mut size = take(size_bytes)?.iter().rev().fold(0u64, |n, &b| n << 8 | u64::from(b));
    if size_flag == 1 {
        size += 256;
    }
    let known = (size_bytes > 0).then_some(size);
    if known.is_some_and(|n| n > most as u64) {
        return Err("larger than it may be");
    }
    let mut out: Vec<u8> = Vec::new();
    let mut state = State { huffman: None, tables: [None, None, None], repeat: [1, 4, 8] };
    loop {
        let h = take(3)?;
        let header = u32::from(h[0]) | u32::from(h[1]) << 8 | u32::from(h[2]) << 16;
        let (last, kind, len) = (header & 1 != 0, header >> 1 & 3, (header >> 3) as usize);
        if len > BLOCK_MOST {
            return Err("block too large");
        }
        match kind {
            0 => {
                let data = take(len)?;
                limit(out.len() + len, most)?;
                out.extend_from_slice(data);
            }
            1 => {
                let byte = take(1)?[0];
                limit(out.len() + len, most)?;
                out.resize(out.len() + len, byte);
            }
            2 => block(take(len)?, &mut state, &mut out, most)?,
            _ => return Err("reserved block type"),
        }
        if last {
            break;
        }
    }
    if known.is_some_and(|n| n != out.len() as u64) {
        return Err("not the size it says");
    }
    if checksum {
        let sum = take(4)?;
        if sum != (xxh64(&out) as u32).to_le_bytes() {
            return Err("checksum does not fit");
        }
    }
    Ok(out)
}

fn limit(len: usize, most: usize) -> Res<()> {
    if len > most {
        return Err("larger than it may be");
    }
    Ok(())
}

/// The literals of a block, and the bytes they took.
fn literals(data: &[u8], state: &mut State) -> Res<(Vec<u8>, usize)> {
    let first = *data.first().ok_or("cut short")?;
    let (kind, format) = (first & 3, first >> 2 & 3);
    if kind < 2 {
        // Raw or a run: the size is in 5, 12 or 20 bits.
        let (header, size) = match format {
            0 | 2 => (1, usize::from(first >> 3)),
            1 => (2, (usize::from(first) >> 4) | usize::from(*data.get(1).ok_or("cut short")?) << 4),
            _ => {
                let b = data.get(1..3).ok_or("cut short")?;
                (3, (usize::from(first) >> 4) | usize::from(b[0]) << 4 | usize::from(b[1]) << 12)
            }
        };
        if size > BLOCK_MOST {
            return Err("block too large");
        }
        if kind == 0 {
            let bytes = data.get(header..header + size).ok_or("cut short")?;
            return Ok((bytes.to_vec(), header + size));
        }
        let byte = *data.get(header).ok_or("cut short")?;
        return Ok((vec![byte; size], header + 1));
    }
    // Compressed with a Huffman table: sizes in 10, 14 or 18 bits each, in one stream or four.
    let (header, bits, streams) = match format {
        0 => (3, 10, 1),
        1 => (3, 10, 4),
        2 => (4, 14, 4),
        _ => (5, 18, 4),
    };
    let b = data.get(..header).ok_or("cut short")?;
    let packed = b.iter().rev().fold(0u64, |n, &b| n << 8 | u64::from(b)) >> 4;
    let (size, compressed) = ((packed & ((1 << bits) - 1)) as usize, (packed >> bits) as usize);
    if size > BLOCK_MOST {
        return Err("block too large");
    }
    let body = data.get(header..header + compressed).ok_or("cut short")?;
    let streams_at = if kind == 2 {
        let (table, used) = Huffman::read(body)?;
        state.huffman = Some(table);
        used
    } else {
        0
    };
    let table = state.huffman.as_ref().ok_or("no Huffman table to repeat")?;
    let body = &body[streams_at..];
    let mut out = Vec::with_capacity(size);
    if streams == 1 {
        table.stream(body, size, &mut out)?;
    } else {
        let sizes = body.get(..6).ok_or("cut short")?;
        let sizes = [0, 2, 4].map(|i| usize::from(u16::from_le_bytes([sizes[i], sizes[i + 1]])));
        let rest = body.len() - 6;
        if sizes.iter().sum::<usize>() > rest {
            return Err("cut short");
        }
        let each = size.div_ceil(4);
        let mut from = 6;
        for (i, len) in sizes.iter().copied().chain([rest - sizes.iter().sum::<usize>()]).enumerate() {
            let count = if i < 3 { each } else { size.saturating_sub(3 * each) };
            table.stream(&body[from..from + len], count, &mut out)?;
            from += len;
        }
    }
    Ok((out, header + compressed))
}

fn block(data: &[u8], state: &mut State, out: &mut Vec<u8>, most: usize) -> Res<()> {
    let (lits, used) = literals(data, state)?;
    let data = &data[used..];
    let first = *data.first().ok_or("cut short")?;
    let (count, mut at) = match first {
        0 => {
            limit(out.len() + lits.len(), most)?;
            out.extend_from_slice(&lits);
            return Ok(());
        }
        1..=127 => (usize::from(first), 1),
        128..=254 => (usize::from(first - 128) << 8 | usize::from(*data.get(1).ok_or("cut short")?), 2),
        255 => {
            let b = data.get(1..3).ok_or("cut short")?;
            (usize::from(b[0]) + (usize::from(b[1]) << 8) + 0x7f00, 3)
        }
    };
    let modes = *data.get(at).ok_or("cut short")?;
    at += 1;
    if modes & 3 != 0 {
        return Err("reserved bits set");
    }
    // Literal lengths, offsets, match lengths: the symbols there can be, and the largest log of the table.
    let kinds: [(&[i16], u32, u32, usize); 3] =
        [(&LITERAL_LENGTHS, 6, 9, 36), (&OFFSETS, 5, 8, 32), (&MATCH_LENGTHS, 6, 9, 53)];
    for (i, &(predefined, log, most_log, symbols)) in kinds.iter().enumerate() {
        let table = match modes >> (6 - 2 * i) & 3 {
            0 => Fse::build(predefined, log)?,
            1 => {
                let symbol = *data.get(at).ok_or("cut short")?;
                at += 1;
                if usize::from(symbol) >= symbols {
                    return Err("symbol out of range");
                }
                Fse::run(symbol)
            }
            2 => {
                let (table, used) = Fse::read(&data[at..], symbols, most_log)?;
                at += used;
                table
            }
            _ => state.tables[i].clone().ok_or("no table to repeat")?,
        };
        state.tables[i] = Some(table);
    }
    let [Some(lengths), Some(offsets), Some(matches)] = &state.tables else { unreachable!() };
    let mut bits = Backward::new(&data[at..])?;
    let mut s = [0; 3].map(|_| 0usize);
    s[0] = bits.take(lengths.log) as usize;
    s[1] = bits.take(offsets.log) as usize;
    s[2] = bits.take(matches.log) as usize;
    let mut done = 0;
    for i in 0..count {
        let (ll, of, ml) = (lengths.cells[s[0]], offsets.cells[s[1]], matches.cells[s[2]]);
        let value = (1u64 << of.symbol) + bits.take(u32::from(of.symbol));
        let (extra, base) = MATCH_EXTRA[usize::from(ml.symbol)];
        let length = base as usize + bits.take(u32::from(extra)) as usize;
        let (extra, base) = LITERAL_EXTRA[usize::from(ll.symbol)];
        let literal = base as usize + bits.take(u32::from(extra)) as usize;
        if bits.left < 0 {
            return Err("sequences cut short");
        }
        if i + 1 < count {
            // The states are updated in the order literal length, match length, offset.
            for (i, cell) in [(0, ll), (2, ml), (1, of)] {
                s[i] = usize::from(cell.base) + bits.take(u32::from(cell.nbits)) as usize;
            }
            if bits.left < 0 {
                return Err("sequences cut short");
            }
        }
        // 1 to 3 name one of the last offsets, shifted by one when no literals come before the match.
        let offset = if value > 3 {
            state.repeat = [value - 3, state.repeat[0], state.repeat[1]];
            value - 3
        } else {
            let index = value as usize - 1 + usize::from(literal == 0);
            let r = state.repeat;
            let (offset, now) = match index {
                0 => (r[0], r),
                1 => (r[1], [r[1], r[0], r[2]]),
                2 => (r[2], [r[2], r[0], r[1]]),
                _ => {
                    let offset = r[0].checked_sub(1).filter(|&o| o > 0).ok_or("bad offset")?;
                    (offset, [offset, r[0], r[1]])
                }
            };
            state.repeat = now;
            offset
        };
        let end = literal.checked_add(done).filter(|&e| e <= lits.len()).ok_or("more literals than there are")?;
        limit(out.len() + literal + length, most)?;
        out.extend_from_slice(&lits[done..end]);
        done = end;
        if offset > out.len() as u64 {
            return Err("offset before the start");
        }
        let from = out.len() - offset as usize;
        for k in 0..length {
            out.push(out[from + k]);
        }
    }
    if bits.left != 0 {
        return Err("sequences do not use all their bits");
    }
    limit(out.len() + lits.len() - done, most)?;
    out.extend_from_slice(&lits[done..]);
    Ok(())
}

/// xxHash64 with a seed of 0, of which the content checksum is the low 32 bits.
fn xxh64(data: &[u8]) -> u64 {
    const P: [u64; 5] =
        [11400714785074694791, 14029467366897019727, 1609587929392839161, 9650029242287828579, 2870177450012600261];
    let word = |b: &[u8]| u64::from_le_bytes(b[..8].try_into().unwrap());
    let round = |acc: u64, input: u64| acc.wrapping_add(input.wrapping_mul(P[1])).rotate_left(31).wrapping_mul(P[0]);
    let merge = |acc: u64, v: u64| (acc ^ round(0, v)).wrapping_mul(P[0]).wrapping_add(P[3]);
    let mut rest = data;
    let mut acc;
    if data.len() >= 32 {
        let mut v = [P[0].wrapping_add(P[1]), P[1], 0, 0u64.wrapping_sub(P[0])];
        while rest.len() >= 32 {
            for (i, lane) in v.iter_mut().enumerate() {
                *lane = round(*lane, word(&rest[8 * i..]));
            }
            rest = &rest[32..];
        }
        acc = v[0]
            .rotate_left(1)
            .wrapping_add(v[1].rotate_left(7))
            .wrapping_add(v[2].rotate_left(12))
            .wrapping_add(v[3].rotate_left(18));
        for lane in v {
            acc = merge(acc, lane);
        }
    } else {
        acc = P[4];
    }
    acc = acc.wrapping_add(data.len() as u64);
    while rest.len() >= 8 {
        acc = (acc ^ round(0, word(rest))).rotate_left(27).wrapping_mul(P[0]).wrapping_add(P[3]);
        rest = &rest[8..];
    }
    if rest.len() >= 4 {
        let n = u64::from(u32::from_le_bytes(rest[..4].try_into().unwrap()));
        acc = (acc ^ n.wrapping_mul(P[0])).rotate_left(23).wrapping_mul(P[1]).wrapping_add(P[2]);
        rest = &rest[4..];
    }
    for &b in rest {
        acc = (acc ^ u64::from(b).wrapping_mul(P[4])).rotate_left(11).wrapping_mul(P[0]);
    }
    acc ^= acc >> 33;
    acc = acc.wrapping_mul(P[1]);
    acc ^= acc >> 29;
    acc = acc.wrapping_mul(P[2]);
    acc ^ acc >> 32
}

#[cfg(test)]
pub(super) mod tests;
