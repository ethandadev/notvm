//! PWG raster, which is what a client with no driver for a printer sends it, made into PDF: macOS's print system
//! takes the second and has no filter for the first. Each page becomes one picture, its rows packed the way PDF's
//! own `RunLengthDecode` unpacks them. A page is read and written row by row.

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};

/// The most pixels a side of a page may have: A3 at 600 dots an inch is within it.
const MOST_SIDE: u32 = 10_000;
/// The most pages of one document.
const MOST_PAGES: usize = 500;
/// The most that is written for one document.
const MOST_OUT: u64 = 1 << 30;

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// What the documents being made at once may come to together. Each may be a gigabyte, and the guest can have as
/// many as it has connections making one.
const MOST_ALL_OUT: u64 = 2 << 30;
static MAKING: AtomicU64 = AtomicU64::new(0);

struct Counted<'a, W> {
    to: &'a mut W,
    at: u64,
    /// What the documents being made, this and others, have written, and the most they may.
    making: &'a AtomicU64,
    most_all: u64,
}

impl<'a, W> Counted<'a, W> {
    fn new(to: &'a mut W) -> Counted<'a, W> {
        Counted { to, at: 0, making: &MAKING, most_all: MOST_ALL_OUT }
    }
}

impl<W> Drop for Counted<'_, W> {
    fn drop(&mut self) {
        self.making.fetch_sub(self.at, Ordering::AcqRel);
    }
}

impl<W: Write> Write for Counted<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let length = bytes.len() as u64;
        if self.at + length > MOST_OUT {
            return Err(bad("the document is too large"));
        }
        // Taken before it is written, and given back with the writer, whichever way it ends.
        if self.making.fetch_add(length, Ordering::AcqRel) + length > self.most_all {
            self.making.fetch_sub(length, Ordering::AcqRel);
            return Err(bad("too many documents are being made"));
        }
        self.at += length;
        self.to.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

/// What a page's header says that matters here.
struct Page {
    width: u32,
    height: u32,
    /// Dots an inch, across and down.
    dpi: (u32, u32),
    /// Bytes a pixel: one for grey, three for colour.
    bytes: usize,
}

fn page(header: &[u8; 1796]) -> io::Result<Page> {
    let word = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap());
    let (width, height) = (word(372), word(376));
    let dpi = (word(276), word(280));
    let (depth, pixel, line, order, space) = (word(384), word(388), word(392), word(396), word(400));
    let bytes = match (space, depth, pixel, order) {
        (18, 8, 8, 0) => 1,  // sGray
        (19, 8, 24, 0) => 3, // sRGB
        _ => return Err(bad("a kind of raster that was not offered")),
    };
    if !(1..=MOST_SIDE).contains(&width) || !(1..=MOST_SIDE).contains(&height) {
        return Err(bad("a page of an impossible size"));
    }
    if dpi.0 == 0 || dpi.1 == 0 || line as usize != width as usize * bytes {
        return Err(bad("a page header that does not add up"));
    }
    Ok(Page { width, height, dpi, bytes })
}

fn byte(from: &mut impl Read) -> io::Result<u8> {
    let mut one = [0];
    from.read_exact(&mut one)?;
    Ok(one[0])
}

/// One row of the raster into `row`, and how many times it comes.
fn read_row(from: &mut impl Read, row: &mut [u8], pixel: usize) -> io::Result<u32> {
    let times = u32::from(byte(from)?) + 1;
    let mut at = 0;
    while at < row.len() {
        match byte(from)? {
            // The rest of the row is white.
            128 => {
                row[at..].fill(0xff);
                at = row.len();
            }
            n @ 0..=127 => {
                let end = at + (usize::from(n) + 1) * pixel;
                if end > row.len() {
                    return Err(bad("a row longer than the page"));
                }
                from.read_exact(&mut row[at..at + pixel])?;
                for next in (at + pixel..end).step_by(pixel) {
                    row.copy_within(at..at + pixel, next);
                }
                at = end;
            }
            n => {
                let end = at + (257 - usize::from(n)) * pixel;
                if end > row.len() {
                    return Err(bad("a row longer than the page"));
                }
                from.read_exact(&mut row[at..end])?;
                at = end;
            }
        }
    }
    Ok(times)
}

/// `row` as PDF's run lengths, without the mark that ends them.
fn run_lengths(row: &[u8], into: &mut Vec<u8>) {
    into.clear();
    let mut at = 0;
    while at < row.len() {
        let run = row[at..].iter().take(128).take_while(|&&b| b == row[at]).count();
        if run > 1 {
            into.extend_from_slice(&[(257 - run) as u8, row[at]]);
            at += run;
            continue;
        }
        // As they are, up to where a run worth having starts.
        let mut end = at + 1;
        while end < row.len()
            && end - at < 128
            && !(end + 2 < row.len() && row[end] == row[end + 1] && row[end] == row[end + 2])
        {
            end += 1;
        }
        into.push((end - at - 1) as u8);
        into.extend_from_slice(&row[at..end]);
        at = end;
    }
}

/// Write the PWG raster read from `from` to `to` as a PDF.
pub fn to_pdf(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    let mut sync = [0; 4];
    from.read_exact(&mut sync)?;
    if &sync != b"RaS2" {
        return Err(bad("not PWG raster"));
    }
    let mut out = Counted::new(to);
    out.write_all(b"%PDF-1.4\n")?;
    // Where each object starts. The first two, the catalogue and the list of pages, are written last.
    let mut objects = vec![0u64; 2];
    let mut pages = Vec::new();
    let mut header = [0; 1796];
    loop {
        // The end of the file, where the next page would begin, is the end of the document.
        let first = from.read(&mut header)?;
        if first == 0 {
            break;
        }
        from.read_exact(&mut header[first..])?;
        if pages.len() == MOST_PAGES {
            return Err(bad("too many pages"));
        }
        let p = page(&header)?;
        let points = |pixels: u32, dpi: u32| f64::from(pixels) * 72.0 / f64::from(dpi);
        let (w, h) = (points(p.width, p.dpi.0), points(p.height, p.dpi.1));
        let number = objects.len() + 1;
        let (picture, length, contents, leaf) = (number, number + 1, number + 2, number + 3);
        objects.push(out.at);
        let colours = if p.bytes == 1 { "DeviceGray" } else { "DeviceRGB" };
        write!(
            out,
            "{picture} 0 obj\n<</Type/XObject/Subtype/Image/Width {}/Height {}/ColorSpace/{colours}\
             /BitsPerComponent 8/Filter/RunLengthDecode/Length {length} 0 R>>\nstream\n",
            p.width, p.height
        )?;
        let start = out.at;
        let mut row = vec![0; p.width as usize * p.bytes];
        let mut packed = Vec::new();
        let mut rows = 0;
        while rows < p.height {
            let times = read_row(from, &mut row, p.bytes)?.min(p.height - rows);
            run_lengths(&row, &mut packed);
            for _ in 0..times {
                out.write_all(&packed)?;
            }
            rows += times;
        }
        out.write_all(&[128])?;
        let size = out.at - start;
        out.write_all(b"\nendstream\nendobj\n")?;
        objects.push(out.at);
        write!(out, "{length} 0 obj\n{size}\nendobj\n")?;
        let draw = format!("q {w:.3} 0 0 {h:.3} 0 0 cm /P Do Q");
        objects.push(out.at);
        write!(out, "{contents} 0 obj\n<</Length {}>>\nstream\n{draw}\nendstream\nendobj\n", draw.len())?;
        objects.push(out.at);
        write!(
            out,
            "{leaf} 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w:.3} {h:.3}]/Contents {contents} 0 R\
             /Resources<</XObject<</P {picture} 0 R>>>>>>\nendobj\n"
        )?;
        pages.push(leaf);
    }
    if pages.is_empty() {
        return Err(bad("a document with no pages"));
    }
    objects[0] = out.at;
    out.write_all(b"1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n")?;
    objects[1] = out.at;
    let kids: String = pages.iter().map(|n| format!("{n} 0 R ")).collect();
    write!(out, "2 0 obj\n<</Type/Pages/Count {}/Kids[{kids}]>>\nendobj\n", pages.len())?;
    let table = out.at;
    write!(out, "xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1)?;
    for at in &objects {
        writeln!(out, "{at:010} 00000 n ")?;
    }
    write!(out, "trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{table}\n%%EOF\n", objects.len() + 1)?;
    out.flush()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A document of one page `width` by `height`, its rows as `body` packs them.
    pub(crate) fn raster(width: u32, height: u32, colour: bool, body: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 1796];
        // Which is how PWG raster tells itself from CUPS's own.
        header[..9].copy_from_slice(b"PwgRaster");
        let mut word = |at: usize, value: u32| header[at..at + 4].copy_from_slice(&value.to_be_bytes());
        let (bytes, space) = if colour { (3, 19) } else { (1, 18) };
        word(276, 300);
        word(280, 300);
        word(372, width);
        word(376, height);
        word(384, 8);
        word(388, 8 * bytes);
        word(392, width * bytes);
        word(400, space);
        [b"RaS2".as_slice(), &header, body].concat()
    }

    fn unpack(mut packed: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        while let [n, rest @ ..] = packed {
            packed = match n {
                128 => break,
                0..=127 => {
                    let (as_is, rest) = rest.split_at(usize::from(*n) + 1);
                    out.extend_from_slice(as_is);
                    rest
                }
                _ => {
                    out.resize(out.len() + 257 - usize::from(*n), rest[0]);
                    &rest[1..]
                }
            };
        }
        out
    }

    #[test]
    fn rows_come_out_as_they_went_in() {
        for row in [&b"a"[..], b"aaaaaaab", b"abcabbbcdd", &[7; 1000], &(0..=255).collect::<Vec<u8>>()] {
            let mut packed = Vec::new();
            run_lengths(row, &mut packed);
            assert_eq!(unpack(&packed), row);
        }
    }

    #[test]
    fn a_page_of_raster_becomes_a_page_of_pdf() {
        // Two rows the same (one pixel as it is, then white to the end), then a row of three of one colour.
        let body = [1, 0, 1, 2, 3, 128, 0, 2, 9, 8, 7];
        let mut pdf = Vec::new();
        to_pdf(&mut raster(3, 3, true, &body).as_slice(), &mut pdf).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n") && pdf.ends_with(b"%%EOF\n"));
        let find = |what: &[u8]| pdf.windows(what.len()).position(|w| w == what).unwrap();
        let picture = &pdf[find(b"stream\n") + 7..find(b"\nendstream")];
        let white = [255; 6];
        let first = [&[1, 2, 3][..], &white].concat();
        assert_eq!(unpack(picture), [&first[..], &first, &[9, 8, 7, 9, 8, 7, 9, 8, 7]].concat());
        find(b"/MediaBox[0 0 0.720 0.720]");
        // The table of objects points at them.
        let text = String::from_utf8_lossy(&pdf);
        let at: usize = text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(pdf[at..].starts_with(b"xref\n"));
        let entries = String::from_utf8_lossy(&pdf[at..]);
        for (number, entry) in entries.lines().skip(3).take_while(|l| l.ends_with("n ")).enumerate() {
            let offset: usize = entry[..10].parse().unwrap();
            assert!(pdf[offset..].starts_with(format!("{} 0 obj", number + 1).as_bytes()), "{number}");
        }
    }

    #[test]
    fn documents_made_at_once_are_held_to_one_total() {
        let making = AtomicU64::new(0);
        let (mut one, mut two) = (Vec::new(), Vec::new());
        let mut first = Counted { to: &mut one, at: 0, making: &making, most_all: 100 };
        let mut second = Counted { to: &mut two, at: 0, making: &making, most_all: 100 };
        first.write_all(&[0; 60]).unwrap();
        assert!(second.write_all(&[0; 60]).is_err());
        assert_eq!(making.load(Ordering::Relaxed), 60);
        drop(first);
        assert_eq!(making.load(Ordering::Relaxed), 0);
        second.write_all(&[0; 60]).unwrap();
        drop(second);
        assert_eq!(making.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn what_does_not_add_up_is_refused() {
        let convert = |raster: Vec<u8>| to_pdf(&mut raster.as_slice(), &mut Vec::new()).is_err();
        assert!(convert(b"RaS2".to_vec()));
        assert!(convert(b"%PDF".to_vec()));
        assert!(convert(raster(2, 1, false, &[0, 2, 0]))); // a run past the end of the row
        assert!(convert(raster(2, 2, false, &[0, 1, 0]))); // a row short
        assert!(convert(raster(100_000, 1, false, &[])));
    }
}
