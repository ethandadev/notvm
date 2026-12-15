//! As much of the Internet Printing Protocol's encoding (RFC 8010) as a printer needs: reading a request's
//! attributes and writing an answer's.

use std::io::{self, Read};

const OPERATION: u8 = 1;
pub const JOB: u8 = 2;
pub const PRINTER: u8 = 4;
const END: u8 = 3;

/// The most of a request before its document.
const MOST: usize = 64 << 10;
/// The most attribute values in one. A value of an attribute with no name of its own takes the name of the one
/// before, so that without a limit the names taken are as many as the values, each as long as a name may be.
const MOST_ATTRIBUTES: usize = 256;
/// The longest name of an attribute, as RFC 8011 has it.
const MOST_NAME: usize = 255;

/// A request as far as its document, which is still to be read.
#[derive(Default)]
pub struct Request {
    pub version: [u8; 2],
    pub operation: u16,
    pub id: u32,
    /// Names and values. The members of a collection are listed under their own names.
    attributes: Vec<(String, Vec<u8>)>,
}

impl Request {
    pub fn value(&self, name: &str) -> Option<&[u8]> {
        self.attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_slice())
    }

    pub fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a [u8]> {
        self.attributes.iter().filter(move |(n, _)| n == name).map(|(_, v)| v.as_slice())
    }

    /// Whether it starts as every request has to.
    pub fn well_formed(&self) -> bool {
        let names: Vec<&str> = self.attributes.iter().take(2).map(|(n, _)| n.as_str()).collect();
        self.id != 0 && names == ["attributes-charset", "attributes-natural-language"]
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        std::str::from_utf8(self.value(name)?).ok()
    }

    pub fn number(&self, name: &str) -> Option<i32> {
        Some(i32::from_be_bytes(self.value(name)?.try_into().ok()?))
    }

    pub fn read(from: &mut impl Read) -> io::Result<Request> {
        let mut head = [0; 8];
        from.read_exact(&mut head)?;
        let mut request = Request {
            version: [head[0], head[1]],
            operation: u16::from_be_bytes([head[2], head[3]]),
            id: u32::from_be_bytes([head[4], head[5], head[6], head[7]]),
            attributes: Vec::new(),
        };
        let mut read = 0;
        let mut piece = |from: &mut dyn Read, length: usize| -> io::Result<Vec<u8>> {
            read += length;
            if read > MOST {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut bytes = vec![0; length];
            from.read_exact(&mut bytes)?;
            Ok(bytes)
        };
        let (mut name, mut member) = (String::new(), None);
        loop {
            let tag = piece(from, 1)?[0];
            if tag == END {
                return Ok(request);
            }
            if tag < 0x10 {
                continue; // the start of a group
            }
            let mut sized = |from: &mut dyn Read| -> io::Result<Vec<u8>> {
                let length = piece(from, 2)?;
                piece(from, usize::from(u16::from_be_bytes([length[0], length[1]])))
            };
            let given = sized(from)?;
            if given.len() > MOST_NAME || request.attributes.len() >= MOST_ATTRIBUTES {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let value = sized(from)?;
            // An empty name is another value of the attribute before.
            if !given.is_empty() {
                name = String::from_utf8_lossy(&given).into_owned();
            }
            match tag {
                0x4a => member = Some(String::from_utf8_lossy(&value).into_owned()),
                0x34 | 0x37 => member = None,
                _ => request.attributes.push((member.clone().unwrap_or_else(|| name.clone()), value)),
            }
        }
    }
}

/// A value of an answer's attribute.
#[derive(Clone)]
pub enum Value {
    Integer(i32),
    Enum(i32),
    Boolean(bool),
    Range(i32, i32),
    /// Dots an inch, both ways.
    Resolution(i32),
    Keyword(String),
    Uri(String),
    Name(String),
    Text(String),
    Mime(String),
    Charset(String),
    Language(String),
    Scheme(String),
    Collection(Vec<(&'static str, Vec<Value>)>),
}

pub struct Answer {
    out: Vec<u8>,
    /// The only attributes of printers and jobs to give, if not all of them.
    only: Option<Vec<String>>,
}

impl Answer {
    pub fn new(request: &Request, status: u16) -> Answer {
        let mut out = vec![if request.version[0] == 1 { 1 } else { 2 }, if request.version[0] == 1 { 1 } else { 0 }];
        out.extend_from_slice(&status.to_be_bytes());
        out.extend_from_slice(&request.id.to_be_bytes());
        let mut answer = Answer { out, only: None };
        answer.group(OPERATION);
        answer.add("attributes-charset", &[Value::Charset("utf-8".into())]);
        answer.add("attributes-natural-language", &[Value::Language("en".into())]);
        answer
    }

    /// From here on, give only the attributes of these names.
    pub fn only(&mut self, names: Vec<String>) {
        self.only = Some(names);
    }

    pub fn group(&mut self, tag: u8) {
        self.out.push(tag);
    }

    fn put(&mut self, tag: u8, name: &str, value: &[u8]) {
        self.out.push(tag);
        for part in [name.as_bytes(), value] {
            let part = &part[..part.len().min(u16::MAX.into())];
            self.out.extend_from_slice(&(part.len() as u16).to_be_bytes());
            self.out.extend_from_slice(part);
        }
    }

    fn value(&mut self, name: &str, value: &Value) {
        match value {
            Value::Integer(n) => self.put(0x21, name, &n.to_be_bytes()),
            Value::Enum(n) => self.put(0x23, name, &n.to_be_bytes()),
            Value::Boolean(b) => self.put(0x22, name, &[u8::from(*b)]),
            Value::Range(a, b) => self.put(0x33, name, &[a.to_be_bytes(), b.to_be_bytes()].concat()),
            Value::Resolution(n) => {
                let both = [&n.to_be_bytes()[..], &n.to_be_bytes(), &[3]].concat();
                self.put(0x32, name, &both)
            }
            Value::Keyword(s) => self.put(0x44, name, s.as_bytes()),
            Value::Uri(s) => self.put(0x45, name, s.as_bytes()),
            Value::Name(s) => self.put(0x42, name, s.as_bytes()),
            Value::Text(s) => self.put(0x41, name, s.as_bytes()),
            Value::Mime(s) => self.put(0x49, name, s.as_bytes()),
            Value::Charset(s) => self.put(0x47, name, s.as_bytes()),
            Value::Language(s) => self.put(0x48, name, s.as_bytes()),
            Value::Scheme(s) => self.put(0x46, name, s.as_bytes()),
            Value::Collection(members) => {
                self.put(0x34, name, b"");
                for (member, values) in members {
                    self.put(0x4a, "", member.as_bytes());
                    for value in values {
                        self.value("", value);
                    }
                }
                self.put(0x37, "", b"");
            }
        }
    }

    pub fn add(&mut self, name: &str, values: &[Value]) {
        if self.only.as_ref().is_some_and(|only| !only.iter().any(|n| n == name)) {
            return;
        }
        for (at, value) in values.iter().enumerate() {
            self.value(if at == 0 { name } else { "" }, value);
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.out.push(END);
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head() -> Vec<u8> {
        vec![2, 0, 0, 0x0b, 0, 0, 0, 1]
    }

    fn entry(tag: u8, name: &[u8], value: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        for part in [name, value] {
            out.extend_from_slice(&(part.len() as u16).to_be_bytes());
            out.extend_from_slice(part);
        }
        out
    }

    #[test]
    fn a_request_is_read_with_its_values() {
        let mut bytes = head();
        bytes.push(OPERATION);
        bytes.extend(entry(0x47, b"attributes-charset", b"utf-8"));
        bytes.extend(entry(0x44, b"requested-attributes", b"a"));
        bytes.extend(entry(0x44, b"", b"b"));
        bytes.push(END);
        let request = Request::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(request.values("requested-attributes").collect::<Vec<_>>(), [b"a", b"b"]);
    }

    /// A long name, and after it as many values as can be put into the room a request has, each of which would take
    /// the name again.
    #[test]
    fn values_that_repeat_a_long_name_are_not_without_end() {
        let mut bytes = head();
        bytes.push(OPERATION);
        bytes.extend(entry(0x44, &[b'x'; 32 << 10], b"a"));
        while bytes.len() < MOST - 5 {
            bytes.extend(entry(0x44, b"", b""));
        }
        bytes.push(END);
        assert!(Request::read(&mut bytes.as_slice()).is_err());
        // Short names, and values without end.
        let mut bytes = head();
        bytes.push(OPERATION);
        bytes.extend(entry(0x44, b"n", b"a"));
        for _ in 0..MOST_ATTRIBUTES + 10 {
            bytes.extend(entry(0x44, b"", b""));
        }
        bytes.push(END);
        assert!(Request::read(&mut bytes.as_slice()).is_err());
    }
}
