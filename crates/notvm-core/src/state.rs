//! Writing down what a machine holds, and reading it back.
//!
//! Numbers are little-endian; anything of varying length carries its length. Nothing is self-describing: the reader
//! asks for what the writer wrote, in the same order, and a version in the file's header says which order that is.

/// What is being written.
#[derive(Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    pub fn bool(&mut self, v: bool) {
        self.u8(v.into());
    }

    pub fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    pub fn bytes(&mut self, v: &[u8]) {
        self.u64(v.len() as u64);
        self.0.extend_from_slice(v);
    }
}

/// What is being read. The file is the user's to keep and may be cut short or damaged, so every read is checked.
pub struct Reader<'a>(&'a [u8]);

/// The file ends early or says something impossible.
pub fn damaged() -> String {
    "the saved state is damaged".into()
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Reader<'a> {
        Reader(data)
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (now, rest) = self.0.split_at_checked(n).ok_or_else(damaged)?;
        self.0 = rest;
        Ok(now)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        self.take(N)?.try_into().map_err(|_| damaged())
    }

    pub fn u8(&mut self) -> Result<u8, String> {
        Ok(self.array::<1>()?[0])
    }

    pub fn bool(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }

    pub fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub fn bytes(&mut self) -> Result<&'a [u8], String> {
        let n = usize::try_from(self.u64()?).map_err(|_| damaged())?;
        self.take(n)
    }

    /// Whether all of it has been read: what a newer writer added at the end may be missing from what an older one
    /// wrote.
    pub fn at_end(&self) -> bool {
        self.0.is_empty()
    }

    /// Nothing may be left over: it would mean writer and reader disagree.
    pub fn finish(&self) -> Result<(), String> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(damaged())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_back() {
        let mut w = Writer::default();
        w.u8(1);
        w.bool(true);
        w.u16(2);
        w.u32(3);
        w.u64(4);
        w.bytes(b"five");
        let mut r = Reader::new(&w.0);
        assert_eq!((r.u8(), r.bool(), r.u16(), r.u32(), r.u64()), (Ok(1), Ok(true), Ok(2), Ok(3), Ok(4)));
        assert_eq!(r.bytes(), Ok(&b"five"[..]));
        assert!(r.finish().is_ok());
    }

    #[test]
    fn a_cut_or_lying_file_is_refused() {
        let mut w = Writer::default();
        w.bytes(b"five");
        assert!(Reader::new(&w.0[..6]).bytes().is_err());
        assert!(Reader::new(&u64::MAX.to_le_bytes()).bytes().is_err());
        assert!(Reader::new(&[0]).finish().is_err());
    }
}
