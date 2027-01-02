//! The index file: what the parser made of one dump, so that opening the dump
//! again reads nothing twice.
//!
//! It is a magic number, the length of the header, the header as JSON (the
//! manifest, the small parts of the graph and where each array is), and then
//! the arrays as they are in memory, each starting on an 8-byte boundary. A
//! reopen maps the file and uses the arrays in place.

use std::{
    fs::File,
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Arc,
};

use memmap2::Mmap;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use super::{column::Stored, SnapshotManifest, SnapshotPayload};
use crate::{graph::DominatorTree, hprof::ObjectGraph};

/// The arrays are in the byte order of the machine that wrote them.
const MAGIC: [u8; 8] = if cfg!(target_endian = "little") {
    *b"MNIDXLE\n"
} else {
    *b"MNIDXBE\n"
};

/// The magic number and the header length.
const PREFIX: usize = 16;

#[derive(Serialize)]
struct HeaderRef<'a> {
    manifest: &'a SnapshotManifest,
    graph: &'a ObjectGraph,
    /// Offset from the first array, and length, both in bytes.
    sections: Vec<(usize, usize)>,
}

#[derive(Deserialize)]
struct Header {
    graph: ObjectGraph,
    sections: Vec<(usize, usize)>,
}

#[derive(Deserialize)]
struct ManifestHeader {
    manifest: SnapshotManifest,
}

/// Returns where in the file the manifest's hash is, for [`set_hash`].
pub(super) fn write(
    file: &File,
    manifest: &SnapshotManifest,
    graph: &ObjectGraph,
    dominator: &DominatorTree,
) -> io::Result<u64> {
    let table = graph.objects.columns();
    let columns = table.iter().copied().chain(dominator.columns());

    // An array equal to the object addresses is held once: the dominator tree
    // lists the same objects.
    let ids: &[u8] = bytemuck::cast_slice(graph.objects.ids());
    let mut arrays: Vec<&dyn Stored> = Vec::new();
    let mut sections = Vec::new();
    let mut end = 0;
    for column in columns {
        let bytes = column.bytes();
        // The same array is seen without reading it.
        if !sections.is_empty() && (std::ptr::eq(bytes, ids) || bytes == ids) {
            sections.push((0, ids.len()));
            continue;
        }
        sections.push((end, bytes.len()));
        arrays.push(column);
        end += bytes.len().next_multiple_of(8);
    }

    let header = serde_json::to_vec(&HeaderRef {
        manifest,
        graph,
        sections,
    })?;
    let hash = header
        .windows(manifest.heap_sha256.len())
        .position(|bytes| bytes == manifest.heap_sha256.as_bytes())
        .expect("the manifest is in the header");
    let mut writer = BufWriter::new(file);
    writer.write_all(&MAGIC)?;
    writer.write_all(&(header.len() as u64).to_le_bytes())?;
    writer.write_all(&header)?;
    pad(&mut writer, header.len())?;
    // Mapped columns are read back to be written, and are most of the dump's
    // objects: each leaves memory again before the next one comes in.
    for column in &arrays {
        column.release();
    }
    for column in arrays {
        let bytes = column.bytes();
        writer.write_all(bytes)?;
        pad(&mut writer, bytes.len())?;
        column.release();
    }
    writer.flush()?;
    Ok((PREFIX + hash) as u64)
}

/// Put `hash`, as long as the one [`write`] was given, in its place.
pub(super) fn set_hash(mut file: &File, at: u64, hash: &str) -> io::Result<()> {
    file.seek(SeekFrom::Start(at))?;
    file.write_all(hash.as_bytes())
}

fn pad(writer: &mut impl Write, written: usize) -> io::Result<()> {
    writer.write_all(&[0; 8][..written.next_multiple_of(8) - written])
}

/// Why an index cannot be used.
#[derive(Debug)]
pub(super) enum ReadError {
    Io(io::Error),
    Corrupt(String),
}

impl From<io::Error> for ReadError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

fn corrupt(reason: impl ToString) -> ReadError {
    ReadError::Corrupt(reason.to_string())
}

/// The manifest alone, without reading the rest of the file.
pub(super) fn read_manifest(path: &Path) -> Result<SnapshotManifest, ReadError> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut prefix = [0_u8; PREFIX];
    file.read_exact(&mut prefix).map_err(corrupt)?;
    let length = header_length(&prefix)?;
    if length as u64 > size {
        return Err(corrupt("the header is cut off"));
    }
    let mut header = vec![0; length];
    file.read_exact(&mut header).map_err(corrupt)?;
    Ok(parse::<ManifestHeader>(&header)?.manifest)
}

fn header_length(prefix: &[u8]) -> Result<usize, ReadError> {
    if prefix.len() < PREFIX || prefix[..8] != MAGIC {
        return Err(corrupt("not an index file"));
    }
    let length = u64::from_le_bytes(prefix[8..PREFIX].try_into().expect("8 bytes"));
    usize::try_from(length).map_err(corrupt)
}

fn parse<T: DeserializeOwned>(header: &[u8]) -> Result<T, ReadError> {
    serde_json::from_slice(header).map_err(corrupt)
}

/// Read the graph and dominator tree of an index whose manifest is `manifest`.
pub(super) fn read(path: &Path, manifest: SnapshotManifest) -> Result<SnapshotPayload, ReadError> {
    let file = File::open(path)?;
    // SAFETY: an index is written under a temporary name and renamed into
    // place, and is never changed afterwards.
    let map = Arc::new(unsafe { Mmap::map(&file)? });
    let length = header_length(&map)?;
    let header = PREFIX
        .checked_add(length)
        .and_then(|end| map.get(PREFIX..end))
        .ok_or_else(|| corrupt("the header is cut off"))?;
    let Header {
        mut graph,
        sections,
    } = parse(header)?;
    let data = PREFIX + length.next_multiple_of(8);

    let mut dominator = DominatorTree::default();
    let mut columns: Vec<&mut dyn Stored> = graph.objects.columns_mut().into_iter().collect();
    columns.extend(dominator.columns_mut());
    if columns.len() != sections.len() {
        return Err(corrupt("wrong number of arrays"));
    }
    for (column, (offset, bytes)) in columns.into_iter().zip(sections) {
        let mapped = data
            .checked_add(offset)
            .is_some_and(|start| column.map(&map, start, bytes));
        if !mapped {
            return Err(corrupt("an array is cut off"));
        }
    }
    if !graph.objects.is_consistent() || !dominator.is_consistent() {
        return Err(corrupt("the arrays do not fit together"));
    }

    Ok(SnapshotPayload {
        manifest,
        object_graph: graph,
        dominator_tree: dominator,
    })
}
