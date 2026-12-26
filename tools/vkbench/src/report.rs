//! What a run says, and what is made of many runs.

/// The median, tenth and ninetieth percentile, taken as `g0bench.c` takes them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Times {
    pub median: f64,
    pub p10: f64,
    pub p90: f64,
}

impl Times {
    pub fn of(mut values: Vec<f64>) -> Self {
        values.sort_by(f64::total_cmp);
        let n = values.len();
        if n == 0 {
            return Self::default();
        }
        Self { median: values[n / 2], p10: values[n / 10], p90: values[n * 9 / 10] }
    }

    /// The middle of several runs, figure by figure.
    pub fn middle(runs: &[Self]) -> Self {
        let of = |pick: fn(&Self) -> f64| median(runs.iter().map(pick).collect());
        Self { median: of(|t| t.median), p10: of(|t| t.p10), p90: of(|t| t.p90) }
    }
}

/// Of an even number the mean of the two in the middle.
pub fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    match n {
        0 => f64::NAN,
        _ if n % 2 == 1 => values[n / 2],
        _ => (values[n / 2 - 1] + values[n / 2]) / 2.0,
    }
}

/// FNV-1a over the bytes, as `g0bench.c` hashes its picture.
pub fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(1_469_598_103_934_665_603, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211))
}

/// The pixels, four bytes each, that are not black.
pub fn lit(picture: &[u8]) -> u64 {
    picture.as_chunks::<4>().0.iter().filter(|pixel| pixel[..3] != [0, 0, 0]).count() as u64
}

/// How many pixels differ in any of their four bytes. A missing pixel differs.
pub fn differing(one: &[u8], other: &[u8]) -> u64 {
    let same = one.as_chunks::<4>().0.iter().zip(other.as_chunks::<4>().0).filter(|(a, b)| a == b).count();
    (one.len().max(other.len()) / 4 - same) as u64
}

/// A picture of blue, green, red, alpha as a PPM file.
pub fn ppm(picture: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut file = format!("P6\n{width} {height}\n255\n").into_bytes();
    file.extend(picture.as_chunks::<4>().0.iter().flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]));
    file
}

/// One row of one run, as the child says it in a line.
#[derive(Clone, Debug, PartialEq)]
pub struct RowResult {
    pub name: String,
    pub loops: usize,
    pub record: Times,
    pub whole: Times,
}

impl RowResult {
    pub fn line(&self) -> String {
        let (r, w) = (self.record, self.whole);
        let Self { name, loops, .. } = self;
        format!("row {name} {loops} {} {} {} {} {} {}", r.median, r.p10, r.p90, w.median, w.p10, w.p90)
    }

    pub fn parse(line: &str) -> Option<Self> {
        let mut words = line.strip_prefix("row ")?.split(' ');
        let name = words.next()?.to_string();
        let loops = words.next()?.parse().ok()?;
        let mut number = || words.next()?.parse::<f64>().ok();
        let record = Times { median: number()?, p10: number()?, p90: number()? };
        let whole = Times { median: number()?, p10: number()?, p90: number()? };
        Some(Self { name, loops, record, whole })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_percentiles_are_those_of_the_c_program() {
        let times = Times::of((0..100).rev().map(f64::from).collect());
        assert_eq!(times, Times { median: 50.0, p10: 10.0, p90: 90.0 });
        assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), 2.5);
        assert!(median(Vec::new()).is_nan());
    }

    #[test]
    fn pixels_are_counted_and_written() {
        let black = [0, 0, 0, 255, 0, 0, 0, 0];
        let one = [1, 2, 3, 255, 0, 0, 0, 0];
        assert_eq!((lit(&black), lit(&one)), (0, 1));
        assert_eq!((differing(&one, &one), differing(&one, &black), differing(&one, &one[..4])), (0, 1, 1));
        assert_eq!(ppm(&one, 2, 1), [&b"P6\n2 1\n255\n"[..], &[3, 2, 1, 0, 0, 0]].concat());
        // FNV-1a's prime, from the C program's start value.
        assert_eq!(hash(&[]), 1_469_598_103_934_665_603);
    }

    #[test]
    fn a_line_comes_back_as_it_left() {
        let times = |median| Times { median, p10: 0.25, p90: 1.5 };
        let row = RowResult { name: "draws_2000".into(), loops: 300, record: times(0.4), whole: times(1.0) };
        assert_eq!(RowResult::parse(&row.line()), Some(row));
        assert_eq!(RowResult::parse("row x 1 2"), None);
    }
}
