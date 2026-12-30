//! An array of numbers that is either built in memory or read from the mapped
//! index file.

use std::{
    fs,
    io::{self, BufWriter, Write},
    ops::Deref,
    path::{Path, PathBuf},
    sync::Arc,
};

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

    /// Take the pages of a mapped column out of memory. They come back from
    /// the file when next read. Nothing happens to a column held in memory.
    fn release(&self);

    /// Take the `bytes` bytes at `start` of `map` as this column. False if
    /// they are not in the file or are not a whole, aligned array.
    fn map(&mut self, map: &Arc<Mmap>, start: usize, bytes: usize) -> bool;
}

impl<T: Pod> Stored for Column<T> {
    fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self)
    }

    fn release(&self) {
        #[cfg(unix)]
        if let Self::Mapped { map, start, length } = self {
            // SAFETY: the map is read-only and backed by a file that nothing
            // changes, so a page read again holds the same bytes.
            let dropped = unsafe {
                map.unchecked_advise_range(
                    memmap2::UncheckedAdvice::DontNeed,
                    *start,
                    *length * size_of::<T>(),
                )
            };
            // A refusal only leaves the pages in memory.
            dropped.ok();
        }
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

/// Where [`spill`] may put its file: the snapshot cache, which is on a disk. The
/// temporary directory is often held in memory, so it is not used.
pub(crate) fn spill_dir() -> Option<PathBuf> {
    match std::env::var_os("MNEMOSYNE_SNAPSHOT_DIR") {
        Some(dir) if !dir.is_empty() => Some(dir.into()),
        _ => dirs::cache_dir().map(|dir| dir.join("mnemosyne")),
    }
}

/// Move columns out of memory: write them to a file in `dir` that has no name,
/// and map it, so that a page comes back only when it is read. The file goes
/// when the last column does. On an error the columns stay as they were.
pub(crate) fn spill<const N: usize>(dir: &Path, columns: [&mut dyn Stored; N]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut writer = BufWriter::new(tempfile::tempfile_in(dir)?);
    let mut sections = Vec::with_capacity(N);
    let mut end = 0;
    for column in &columns {
        let bytes = column.bytes();
        writer.write_all(bytes)?;
        writer.write_all(&[0; 8][..bytes.len().next_multiple_of(8) - bytes.len()])?;
        sections.push((end, bytes.len()));
        end += bytes.len().next_multiple_of(8);
    }
    let file = writer.into_inner().map_err(|err| err.into_error())?;
    // SAFETY: the file has no name and only this map holds it, so nothing
    // changes it while it is mapped.
    let map = Arc::new(unsafe { Mmap::map(&file)? });
    for (column, (start, bytes)) in columns.into_iter().zip(sections) {
        assert!(column.map(&map, start, bytes), "written above");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spilled_columns_hold_the_same_items() {
        let dir = tempfile::tempdir().unwrap();
        let mut short: Column<u16> = vec![1, 2, 3].into();
        let mut empty: Column<u64> = Column::default();
        let mut long: Column<u64> = vec![u64::MAX, 7].into();

        spill(dir.path(), [&mut short, &mut empty, &mut long]).unwrap();

        assert!(matches!(short, Column::Mapped { .. }));
        assert_eq!(*short, [1, 2, 3]);
        assert!(empty.is_empty());
        assert_eq!(*long, [u64::MAX, 7]);
        // Released pages come back from the file.
        long.release();
        assert_eq!(*long, [u64::MAX, 7]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
