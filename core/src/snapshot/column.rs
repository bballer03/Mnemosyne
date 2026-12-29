//! An array of numbers that is either built in memory or read from the mapped
//! index file.

use std::{ops::Deref, sync::Arc};

use bytemuck::Pod;
use memmap2::Mmap;

#[derive(Debug, Clone)]
pub(crate) enum Column<T> {
    Built(Vec<T>),
    /// Built, and held by more than one owner.
    Shared(Arc<Vec<T>>),
    Mapped {
        map: Arc<Mmap>,
        start: usize,
        length: usize,
    },
}

impl<T> Default for Column<T> {
    fn default() -> Self {
        Self::Built(Vec::new())
    }
}

impl<T: Pod> From<Vec<T>> for Column<T> {
    fn from(items: Vec<T>) -> Self {
        Self::Built(items)
    }
}

impl<T: Pod> Deref for Column<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        match self {
            Self::Built(items) => items,
            Self::Shared(items) => items,
            Self::Mapped { map, start, length } => {
                bytemuck::cast_slice(&map[*start..*start + *length * size_of::<T>()])
            }
        }
    }
}

impl<T: Pod> Column<T> {
    /// The array as one that can change, copied out of the file if it is there.
    pub(crate) fn vec(&mut self) -> &mut Vec<T> {
        if !matches!(self, Self::Built(_)) {
            *self = Self::Built(self.to_vec());
        }
        match self {
            Self::Built(items) => items,
            _ => unreachable!("copied out above"),
        }
    }

    /// Let clones from now on share the array instead of copying it.
    pub(crate) fn share(&mut self) {
        if let Self::Built(items) = self {
            *self = Self::Shared(Arc::new(std::mem::take(items)));
        }
    }
}

/// A [`Column`] of any element type, to write it and to map it back.
pub(crate) trait Stored {
    fn bytes(&self) -> &[u8];

    /// Take the `bytes` bytes at `start` of `map` as this column. False if
    /// they are not in the file or are not a whole, aligned array.
    fn map(&mut self, map: &Arc<Mmap>, start: usize, bytes: usize) -> bool;
}

impl<T: Pod> Stored for Column<T> {
    fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self)
    }

    fn map(&mut self, map: &Arc<Mmap>, start: usize, bytes: usize) -> bool {
        let section = start.checked_add(bytes).and_then(|end| map.get(start..end));
        let Some(Ok(items)) = section.map(bytemuck::try_cast_slice::<u8, T>) else {
            return false;
        };
        *self = Self::Mapped {
            map: Arc::clone(map),
            start,
            length: items.len(),
        };
        true
    }
}
