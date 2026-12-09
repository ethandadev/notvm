//! Minimal flattened device tree (FDT) writer.

pub struct Fdt {
    structs: Vec<u8>,
    strings: Vec<u8>,
}

const FDT_BEGIN_NODE: u32 = 1;
const FDT_END_NODE: u32 = 2;
const FDT_PROP: u32 = 3;
const FDT_END: u32 = 9;

impl Fdt {
    pub fn new() -> Fdt {
        Fdt { structs: Vec::new(), strings: Vec::new() }
    }

    fn tok(&mut self, v: u32) {
        self.structs.extend_from_slice(&v.to_be_bytes());
    }

    fn pad(&mut self) {
        while self.structs.len() % 4 != 0 {
            self.structs.push(0);
        }
    }

    fn string_off(&mut self, s: &str) -> u32 {
        let needle = [s.as_bytes(), &[0]].concat();
        if let Some(pos) = self.strings.windows(needle.len()).position(|w| w == needle.as_slice()) {
            return pos as u32;
        }
        let off = self.strings.len() as u32;
        self.strings.extend_from_slice(&needle);
        off
    }

    pub fn begin_node(&mut self, name: &str) {
        self.tok(FDT_BEGIN_NODE);
        self.structs.extend_from_slice(name.as_bytes());
        self.structs.push(0);
        self.pad();
    }

    pub fn end_node(&mut self) {
        self.tok(FDT_END_NODE);
    }

    pub fn prop(&mut self, name: &str, data: &[u8]) {
        let off = self.string_off(name);
        self.tok(FDT_PROP);
        self.tok(data.len() as u32);
        self.tok(off);
        self.structs.extend_from_slice(data);
        self.pad();
    }

    pub fn prop_empty(&mut self, name: &str) {
        self.prop(name, &[]);
    }

    pub fn prop_u32(&mut self, name: &str, v: u32) {
        self.prop(name, &v.to_be_bytes());
    }

    pub fn prop_u64(&mut self, name: &str, v: u64) {
        self.prop(name, &v.to_be_bytes());
    }

    pub fn prop_cells(&mut self, name: &str, cells: &[u32]) {
        let data: Vec<u8> = cells.iter().flat_map(|c| c.to_be_bytes()).collect();
        self.prop(name, &data);
    }

    /// One or more NUL-terminated strings (a `stringlist`).
    pub fn prop_strs(&mut self, name: &str, vals: &[&str]) {
        let mut data = Vec::new();
        for v in vals {
            data.extend_from_slice(v.as_bytes());
            data.push(0);
        }
        self.prop(name, &data);
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.tok(FDT_END);
        let rsvmap_off = 40u32;
        let struct_off = rsvmap_off + 16; // one empty reservation entry
        let strings_off = struct_off + self.structs.len() as u32;
        let total = (strings_off + self.strings.len() as u32 + 3) & !3; // pad blob to 4 bytes
        let mut out = Vec::with_capacity(total as usize);
        for v in [
            0xd00d_feedu32,
            total,
            struct_off,
            strings_off,
            rsvmap_off,
            17,
            16,
            0,
            self.strings.len() as u32,
            self.structs.len() as u32,
        ] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        out.extend_from_slice(&[0u8; 16]);
        out.extend_from_slice(&self.structs);
        out.extend_from_slice(&self.strings);
        out.resize(total as usize, 0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_is_valid() {
        let mut f = Fdt::new();
        f.begin_node("");
        f.prop_u32("#address-cells", 2);
        f.prop_strs("compatible", &["a", "b"]);
        f.end_node();
        let blob = f.finish();
        assert_eq!(&blob[0..4], &0xd00dfeedu32.to_be_bytes());
        assert_eq!(u32::from_be_bytes(blob[4..8].try_into().unwrap()) as usize, blob.len());
        assert_eq!(blob.len() % 4, 0);
    }
}
