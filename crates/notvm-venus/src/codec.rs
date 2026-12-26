//! What the generated types are read and written with: arrays with their lengths in front,
//! strings, optional structures, chains and the two unions. Every length is checked against what
//! is left of the stream, and against a limit where the elements are structures, before anything
//! is allocated for it.

use crate::generated::{structure_name, VkClearDepthStencilValue};
use crate::handles::Kind;
use crate::wire::Reader;
use crate::Error;

/// Structures in one array.
pub const MAX_ITEMS: u64 = 1 << 14;
/// Structures and strings in one command, all arrays together.
pub const MAX_ELEMENTS: u64 = 1 << 16;
/// Elements or bytes the guest may ask to have filled by one command.
pub const MAX_WANTED: u64 = 16 << 20;
/// Structures chained to one.
pub const MAX_CHAIN: usize = 64;

/// What visits the handles of a command: the value, its kind and whether it may be null.
pub type Visit<'a> = dyn FnMut(&mut u64, Kind, bool) -> Result<(), Error> + 'a;

/// Anything that is read and written whole.
pub trait Item: Default {
    /// Whether it counts against the limits on structures; a plain number is bounded by the
    /// stream it is in.
    const COUNTED: bool = true;
    fn read(r: &mut Reader<'_>) -> Result<Self, Error>;
    fn write(&self, w: &mut Writer);
}

/// A structure that the guest sends partly filled: of one it wants to have filled it says only
/// the types, the array lengths, the handles and the counts.
pub trait Partial: Item {
    fn read_partial(r: &mut Reader<'_>) -> Result<Self, Error>;
    fn write_partial(&self, w: &mut Writer);
}

/// The members of a structure, after its type and chain.
pub trait Body {
    fn read_body(&mut self, r: &mut Reader<'_>) -> Result<(), Error>;
    fn write_body(&self, w: &mut Writer);
}

pub trait PartialBody {
    fn read_partial_body(&mut self, r: &mut Reader<'_>) -> Result<(), Error>;
    fn write_partial_body(&self, w: &mut Writer);
}

macro_rules! numbers {
    ($($type:ty: $read:ident as $word:ty),*) => {$(
        impl Item for $type {
            const COUNTED: bool = false;
            fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
                Ok(<$type>::from_le_bytes((r.$read()? as $word).to_le_bytes()))
            }
            fn write(&self, w: &mut Writer) {
                w.bytes.extend((<$word>::from_le_bytes(self.to_le_bytes())).to_le_bytes());
            }
        }
    )*};
}

numbers!(u32: u32 as u32, i32: u32 as u32, f32: u32 as u32, u64: u64 as u64, i64: u64 as u64, f64: u64 as u64);

/// A value of fewer than four bytes takes four.
impl Item for u8 {
    const COUNTED: bool = false;
    fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        Ok(r.u32()? as u8)
    }
    fn write(&self, w: &mut Writer) {
        w.u32(u32::from(*self));
    }
}

/// Two bytes take four as well. Arrays of them would be packed, which no structure we read has.
impl Item for u16 {
    const COUNTED: bool = false;
    fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        Ok(r.u32()? as u16)
    }
    fn write(&self, w: &mut Writer) {
        w.u32(u32::from(*self));
    }
}

/// Writes a stream: a reply, or what a guest would send.
#[derive(Clone, Debug, Default)]
pub struct Writer {
    pub bytes: Vec<u8>,
}

impl Writer {
    pub fn u32(&mut self, value: u32) {
        self.bytes.extend(value.to_le_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.bytes.extend(value.to_le_bytes());
    }

    /// Bytes, and the padding to a multiple of four.
    fn padded(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
    }

    /// An array of bytes with its length in front.
    pub fn blob(&mut self, bytes: &[u8]) {
        self.u64(bytes.len() as u64);
        self.padded(bytes);
    }

    pub fn option_blob(&mut self, bytes: Option<&[u8]>) {
        self.blob(bytes.unwrap_or_default());
    }

    /// An array of a fixed length: cut or filled with zeros to it.
    pub fn fixed_bytes(&mut self, bytes: &[u8], count: usize) {
        let mut all = bytes[..bytes.len().min(count)].to_vec();
        all.resize(count, 0);
        self.blob(&all);
    }

    pub fn items<T: Item>(&mut self, items: &[T]) {
        self.u64(items.len() as u64);
        for item in items {
            item.write(self);
        }
    }

    pub fn option_items<T: Item>(&mut self, items: Option<&[T]>) {
        self.items(items.unwrap_or_default());
    }

    pub fn fixed<T: Item>(&mut self, items: &[T], count: usize) {
        self.u64(count as u64);
        for i in 0..count {
            match items.get(i) {
                Some(item) => item.write(self),
                None => T::default().write(self),
            }
        }
    }

    pub fn fixed_partial<T: Partial>(&mut self, items: &[T], count: usize) {
        self.u64(count as u64);
        for i in 0..count {
            match items.get(i) {
                Some(item) => item.write_partial(self),
                None => T::default().write_partial(self),
            }
        }
    }

    /// A string with its final zero, or a null pointer.
    pub fn string(&mut self, string: Option<&[u8]>) {
        match string {
            Some(string) => {
                self.u64(string.len() as u64 + 1);
                let mut all = string.to_vec();
                all.push(0);
                self.padded(&all);
            }
            None => self.u64(0),
        }
    }

    pub fn strings(&mut self, strings: &[Vec<u8>]) {
        self.u64(strings.len() as u64);
        for string in strings {
            self.string(Some(string));
        }
    }

    pub fn optional<T: Item>(&mut self, value: Option<&T>) {
        match value {
            Some(value) => self.boxed(value),
            None => self.u64(0),
        }
    }

    /// A pointer that is there, and what it points at.
    pub fn boxed<T: Item>(&mut self, value: &T) {
        self.u64(1);
        value.write(self);
    }
}

impl<'a> Reader<'a> {
    /// Room for `count` elements of an array that the guest wants filled or that take no bytes.
    pub fn capacity(&mut self, count: u64) -> Result<usize, Error> {
        if count > MAX_ITEMS {
            return Err(Error::Limit("array"));
        }
        self.spend(count)?;
        Ok(count as usize)
    }

    /// The length in front of an array: 0 for a null pointer, else what the structure says.
    fn length(&mut self, count: u64, required: bool) -> Result<u64, Error> {
        let length = self.u64()?;
        if length == count || (length == 0 && !required) {
            Ok(length)
        } else {
            Err(Error::Invalid("array length"))
        }
    }

    fn many<T: Item>(&mut self, count: u64) -> Result<Vec<T>, Error> {
        // Every element is at least four bytes long.
        if count > self.remaining() as u64 / 4 {
            return Err(Error::Truncated);
        }
        if T::COUNTED {
            self.capacity(count)?;
        }
        let mut items = Vec::with_capacity(count as usize);
        for _ in 0..count {
            items.push(T::read(self)?);
        }
        Ok(items)
    }

    pub fn items<T: Item>(&mut self, count: u64, required: bool) -> Result<Vec<T>, Error> {
        let length = self.length(count, required)?;
        self.many(length)
    }

    /// An array of any length, as replies have them.
    pub fn any_items<T: Item>(&mut self) -> Result<Vec<T>, Error> {
        let length = self.u64()?;
        self.many(length)
    }

    pub fn option_items<T: Item>(&mut self) -> Result<Option<Vec<T>>, Error> {
        let items = self.any_items()?;
        Ok((!items.is_empty()).then_some(items))
    }

    fn some_bytes(&mut self, length: u64) -> Result<Vec<u8>, Error> {
        let length = usize::try_from(length).map_err(|_| Error::Truncated)?;
        Ok(self.bytes(length)?.to_vec())
    }

    pub fn blob(&mut self, count: u64, required: bool) -> Result<Vec<u8>, Error> {
        let length = self.length(count, required)?;
        self.some_bytes(length)
    }

    pub fn any_blob(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let length = self.u64()?;
        let bytes = self.some_bytes(length)?;
        Ok((!bytes.is_empty()).then_some(bytes))
    }

    pub fn fixed_bytes(&mut self, count: u64) -> Result<Vec<u8>, Error> {
        self.blob(count, true)
    }

    pub fn fixed<T: Item>(&mut self, count: u64) -> Result<Vec<T>, Error> {
        self.items(count, true)
    }

    pub fn fixed_partial<T: Partial>(&mut self, count: u64) -> Result<Vec<T>, Error> {
        self.length(count, true)?;
        let room = self.capacity(count)?;
        (0..room).map(|_| T::read_partial(self)).collect()
    }

    /// The room the guest has for an answer: `None` for a null pointer.
    pub fn wanted(&mut self, count: u64) -> Result<Option<u32>, Error> {
        let length = self.length(count, false)?;
        if length > MAX_WANTED {
            return Err(Error::Limit("array"));
        }
        Ok((length != 0).then_some(length as u32))
    }

    /// The same for an array of which something is read or kept for every element.
    pub fn wanted_items(&mut self, count: u64) -> Result<Option<u32>, Error> {
        let room = self.wanted(count)?;
        if let Some(room) = room {
            self.capacity(u64::from(room))?;
        }
        Ok(room)
    }

    /// A string, without its final zero: what follows an inner zero is dropped, as C would.
    pub fn string(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let length = self.u64()?;
        if length == 0 {
            return Ok(None);
        }
        let mut bytes = self.some_bytes(length)?;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len() - 1);
        bytes.truncate(end);
        Ok(Some(bytes))
    }

    pub fn strings(&mut self, count: u64) -> Result<Vec<Vec<u8>>, Error> {
        let length = self.length(count, true)?;
        if length > self.remaining() as u64 / 8 {
            return Err(Error::Truncated);
        }
        let room = self.capacity(length)?;
        (0..room).map(|_| self.string()?.ok_or(Error::Invalid("missing string"))).collect()
    }

    pub fn optional<T: Item>(&mut self) -> Result<Option<Box<T>>, Error> {
        if self.pointer()? {
            Ok(Some(Box::new(T::read(self)?)))
        } else {
            Ok(None)
        }
    }

    pub fn boxed<T: Item>(&mut self) -> Result<Box<T>, Error> {
        self.required()?;
        Ok(Box::new(T::read(self)?))
    }

    /// The `sType` of a structure.
    pub fn stype(&mut self, expected: u32) -> Result<(), Error> {
        if self.u32()? == expected {
            Ok(())
        } else {
            Err(Error::Invalid("structure type"))
        }
    }

    /// The types of a chain, from the outside in. One that `known` does not take ends the
    /// context, by name.
    pub fn chain(&mut self, known: impl Fn(u32) -> bool) -> Result<Vec<u32>, Error> {
        let mut kinds = Vec::new();
        while self.pointer()? {
            let kind = self.u32()?;
            if !known(kind) {
                return Err(Error::Unsupported(structure_name(kind)));
            }
            if kinds.contains(&kind) || kinds.len() == MAX_CHAIN {
                return Err(Error::Invalid("structure chain"));
            }
            kinds.push(kind);
        }
        Ok(kinds)
    }
}

/// `VkClearColorValue`: the guest says which member it wrote.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VkClearColorValue {
    Float32([f32; 4]),
    Int32([i32; 4]),
    Uint32([u32; 4]),
}

impl Default for VkClearColorValue {
    fn default() -> Self {
        Self::Float32([0.0; 4])
    }
}

fn four<T: Item + Copy>(r: &mut Reader<'_>) -> Result<[T; 4], Error> {
    r.stype_array(4)?;
    Ok([T::read(r)?, T::read(r)?, T::read(r)?, T::read(r)?])
}

impl<'a> Reader<'a> {
    fn stype_array(&mut self, count: u64) -> Result<(), Error> {
        self.length(count, true).map(|_| ())
    }
}

impl Item for VkClearColorValue {
    fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        match r.u32()? {
            0 => Ok(Self::Float32(four(r)?)),
            1 => Ok(Self::Int32(four(r)?)),
            2 => Ok(Self::Uint32(four(r)?)),
            _ => Err(Error::Invalid("union tag")),
        }
    }

    fn write(&self, w: &mut Writer) {
        match self {
            Self::Float32(v) => {
                w.u32(0);
                w.fixed(v, 4);
            }
            Self::Int32(v) => {
                w.u32(1);
                w.fixed(v, 4);
            }
            Self::Uint32(v) => {
                w.u32(2);
                w.fixed(v, 4);
            }
        }
    }
}

/// `VkClearValue`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VkClearValue {
    Color(VkClearColorValue),
    DepthStencil { depth: f32, stencil: u32 },
}

impl Default for VkClearValue {
    fn default() -> Self {
        Self::Color(VkClearColorValue::default())
    }
}

impl Item for VkClearValue {
    fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        match r.u32()? {
            0 => Ok(Self::Color(VkClearColorValue::read(r)?)),
            1 => {
                let value = VkClearDepthStencilValue::read(r)?;
                Ok(Self::DepthStencil { depth: value.depth, stencil: value.stencil })
            }
            _ => Err(Error::Invalid("union tag")),
        }
    }

    fn write(&self, w: &mut Writer) {
        match self {
            Self::Color(color) => {
                w.u32(0);
                color.write(w);
            }
            Self::DepthStencil { depth, stencil } => {
                w.u32(1);
                VkClearDepthStencilValue { depth: *depth, stencil: *stencil }.write(w);
            }
        }
    }
}
