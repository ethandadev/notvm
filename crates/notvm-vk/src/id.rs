//! Ids: an index into a table and a generation, so that the id of a destroyed object finds
//! nothing instead of its successor.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use crate::{Error, Result};

/// The most objects of one kind.
pub const MAX_OBJECTS: usize = 1 << 20;

/// Names a `T` in its [`Table`].
pub struct Id<T> {
    index: u32,
    generation: u32,
    kind: PhantomData<fn() -> T>,
}

impl<T> Id<T> {
    /// The id as one number, for a front end's handles. Never 0, which is Vulkan's null handle.
    pub fn to_bits(self) -> u64 {
        u64::from(self.generation) << 32 | u64::from(self.index)
    }

    /// Any number is allowed: one that names nothing is found out when it is used.
    pub fn from_bits(bits: u64) -> Self {
        Self { index: bits as u32, generation: (bits >> 32) as u32, kind: PhantomData }
    }
}

// Derived ones would ask the same of `T`.
impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Id<T> {}

impl<T> PartialEq for Id<T> {
    fn eq(&self, other: &Self) -> bool {
        self.to_bits() == other.to_bits()
    }
}

impl<T> Eq for Id<T> {}

impl<T> Hash for Id<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.to_bits().hash(state);
    }
}

impl<T> fmt::Debug for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.index, self.generation)
    }
}

struct Entry<T> {
    /// Odd while there is a value, even while there is none.
    generation: u32,
    value: Option<T>,
}

pub struct Table<T> {
    entries: Vec<Entry<T>>,
    free: Vec<u32>,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self { entries: Vec::new(), free: Vec::new() }
    }
}

impl<T> Table<T> {
    pub fn insert(&mut self, value: T) -> Result<Id<T>> {
        let index = match self.free.pop() {
            Some(index) => index,
            None if self.entries.len() < MAX_OBJECTS => {
                self.entries.push(Entry { generation: 0, value: None });
                self.entries.len() as u32 - 1
            }
            None => return Err(Error::OutOfMemory),
        };
        let entry = &mut self.entries[index as usize];
        entry.generation += 1;
        entry.value = Some(value);
        Ok(Id { index, generation: entry.generation, kind: PhantomData })
    }

    /// Whether the next [`insert`](Self::insert) succeeds.
    pub(crate) fn has_room(&self) -> bool {
        !self.free.is_empty() || self.entries.len() < MAX_OBJECTS
    }

    pub fn get(&self, id: Id<T>) -> Result<&T> {
        let entry = self.entries.get(id.index as usize).filter(|entry| entry.generation == id.generation);
        entry.and_then(|entry| entry.value.as_ref()).ok_or(Error::Stale)
    }

    pub fn get_mut(&mut self, id: Id<T>) -> Result<&mut T> {
        let entry = self.entries.get_mut(id.index as usize).filter(|entry| entry.generation == id.generation);
        entry.and_then(|entry| entry.value.as_mut()).ok_or(Error::Stale)
    }

    pub fn remove(&mut self, id: Id<T>) -> Result<T> {
        self.get(id)?;
        let entry = &mut self.entries[id.index as usize];
        entry.generation += 1;
        // A place whose generations are used up is never taken again.
        if entry.generation < u32::MAX - 1 {
            self.free.push(id.index);
        }
        entry.value.take().ok_or(Error::Stale)
    }

    pub fn len(&self) -> usize {
        self.entries.iter().filter(|entry| entry.value.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_id_does_not_find_its_successor() {
        let mut table = Table::default();
        let old = table.insert("old").unwrap();
        assert_eq!(table.remove(old), Ok("old"));
        let new = table.insert("new").unwrap();
        assert_eq!(table.get(old), Err(Error::Stale));
        assert_eq!(table.remove(old), Err(Error::Stale));
        assert_eq!(table.get(Id::from_bits(new.to_bits())), Ok(&"new"));
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn made_up_ids_find_nothing() {
        let mut table = Table::default();
        assert_ne!(table.insert(1).unwrap().to_bits(), 0);
        for bits in [0, 1, 1 << 32 | 1, 2 << 32, u64::MAX] {
            assert_eq!(table.get(Id::from_bits(bits)), Err(Error::Stale), "{bits:#x}");
        }
    }
}
