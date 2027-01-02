//! Field values and primitive array contents, read from the dump when asked.
//!
//! The parser keeps none of them. The first question opens the dump and finds
//! where each object's record is; a value is then a slice of the mapped file.
//! See docs/parity/specs/P1-03-lazy-values.md.

use super::gzip;
use super::heaps::HeapCounter;
use super::object_graph::{field_types, field_value_size};
use super::tags::*;
use super::{ObjectId, ObjectKind};
use memmap2::Mmap;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;
use tracing::warn;

/// What a question about values gets when the dump cannot answer it.
pub const DUMP_UNAVAILABLE: &str = "not available: dump file missing or changed";

/// What tells that a file is still the one that was parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    length: u64,
    modified: Option<SystemTime>,
}

pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stamp {
        length: meta.len(),
        modified: meta.modified().ok(),
    })
}

#[derive(Debug)]
enum Bytes {
    Mapped(Mmap),
    Memory(Arc<[u8]>),
}

impl std::ops::Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Mapped(map) => map,
            Self::Memory(bytes) => bytes,
        }
    }
}

impl Bytes {
    /// Take the pages of a part of the mapped dump out of memory. They come
    /// back from the file when next read.
    fn release(&self, start: usize, length: usize) {
        #[cfg(unix)]
        if let Self::Mapped(map) = self {
            // SAFETY: the map is read-only and backed by a file that nothing
            // changes, so a page read again holds the same bytes.
            let dropped = unsafe {
                map.unchecked_advise_range(memmap2::UncheckedAdvice::DontNeed, start, length)
            };
            // A refusal only leaves the pages in memory.
            dropped.ok();
        }
    }
}

/// How much of the dump the offset scan keeps in memory.
const SCAN_WINDOW: usize = 32 << 20;

/// How much reading values may bring in before the dump's pages are released.
/// A read costs its length and [`READ_COST`].
const READ_WINDOW: usize = 256 << 20;
const READ_COST: usize = 256;

/// Where the data of each row starts in the dump, 0 for a row with none.
#[derive(Debug)]
enum Offsets {
    Small(Vec<u32>),
    Large(Vec<u64>),
}

#[derive(Debug)]
struct Opened {
    bytes: Bytes,
    offsets: Offsets,
    /// The cost of the reads since the pages were last released.
    read: AtomicUsize,
}

/// The values of a heap's objects.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Values {
    /// The dump file, and what it looked like when it was parsed.
    file: Option<(PathBuf, Option<Stamp>)>,
    /// The dump itself, when it was parsed from memory.
    #[serde(skip)]
    memory: Option<Arc<[u8]>>,
    /// The heap of the file that was parsed, from 1; 0 for a graph by hand.
    heap: u32,
    #[serde(skip)]
    opened: OnceLock<Option<Arc<Opened>>>,
}

impl Values {
    pub(crate) fn file(path: &Path, stamp: Option<Stamp>, heap: u32) -> Self {
        Self {
            heap,
            file: Some((path.to_path_buf(), stamp)),
            ..Self::default()
        }
    }

    pub(crate) fn memory(bytes: &[u8], heap: u32) -> Self {
        Self {
            heap,
            memory: Some(bytes.into()),
            ..Self::default()
        }
    }

    /// Look the rows up again, after a test moved them.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn forget_rows(&mut self) {
        self.opened = OnceLock::new();
    }

    /// Whether values can be given: the dump can be read, or there is none, as
    /// for a graph made by hand. `rows` and `number_of` describe the objects.
    pub(crate) fn available(
        &self,
        rows: usize,
        number_of: impl Fn(ObjectId) -> Option<usize>,
    ) -> bool {
        (self.file.is_none() && self.memory.is_none()) || self.opened(rows, number_of).is_some()
    }

    fn opened(
        &self,
        rows: usize,
        number_of: impl Fn(ObjectId) -> Option<usize>,
    ) -> Option<&Opened> {
        self.opened
            .get_or_init(|| {
                let bytes = match &self.memory {
                    Some(bytes) => Bytes::Memory(bytes.clone()),
                    None => {
                        let (path, then) = self.file.as_ref()?;
                        if then.is_none() || *then != stamp(path) {
                            return None;
                        }
                        let mut file = File::open(path).ok()?;
                        if gzip::is_gzip(&mut file).ok()? {
                            file = gzip::unpack(file)
                                .map_err(|error| warn!("cannot unpack the dump: {error}"))
                                .ok()?;
                        }
                        // SAFETY: a dump is not written to while it is read,
                        // and its length and time were just checked. An
                        // unpacked copy has no name, so only we have it.
                        Bytes::Mapped(unsafe { Mmap::map(&file) }.ok()?)
                    }
                };
                let offsets = find_offsets(&bytes, self.heap, rows, number_of)?;
                Some(Arc::new(Opened {
                    bytes,
                    offsets,
                    read: AtomicUsize::new(0),
                }))
            })
            .as_deref()
    }

    /// The field values of an instance or the content of a primitive array, as
    /// they are in the dump. Empty for anything else, and if the dump cannot
    /// be read.
    /// The elements of the object array at `row`: `length` identifiers of
    /// `width` bytes. Empty if the dump cannot be read.
    pub(crate) fn elements(
        &self,
        row: usize,
        length: usize,
        width: usize,
        rows: usize,
        number_of: impl Fn(ObjectId) -> Option<usize>,
    ) -> &[u8] {
        let Some(opened) = self.opened(rows, number_of) else {
            return &[];
        };
        let start = match &opened.offsets {
            Offsets::Small(offsets) => offsets[row] as usize,
            Offsets::Large(offsets) => offsets[row] as usize,
        };
        if start == 0 {
            return &[];
        }
        opened
            .bytes
            .get(start..start + length * width)
            .unwrap_or_default()
    }

    pub(crate) fn read(
        &self,
        row: usize,
        kind: ObjectKind,
        rows: usize,
        number_of: impl Fn(ObjectId) -> Option<usize>,
    ) -> &[u8] {
        if matches!(kind, ObjectKind::ObjectArray { .. }) {
            return &[];
        }
        let Some(opened) = self.opened(rows, number_of) else {
            return &[];
        };
        let start = match &opened.offsets {
            Offsets::Small(offsets) => offsets[row] as usize,
            Offsets::Large(offsets) => offsets[row] as usize,
        };
        if start == 0 {
            return &[];
        }
        let length = match kind {
            // The record holds the length just before the data.
            ObjectKind::Instance => opened.bytes[..start]
                .last_chunk::<4>()
                .map_or(0, |bytes| u32::from_be_bytes(*bytes) as usize),
            ObjectKind::PrimitiveArray {
                element_type,
                length,
            } => {
                // The identifier size only matters for references.
                length as usize * usize::from(field_value_size(element_type, 8).unwrap_or(0))
            }
            ObjectKind::ObjectArray { .. } => 0,
        };
        // A walk over every object would otherwise hold the whole dump.
        let cost = length + READ_COST;
        if opened.read.fetch_add(cost, Ordering::Relaxed) + cost >= READ_WINDOW {
            opened.read.store(0, Ordering::Relaxed);
            opened.bytes.release(0, opened.bytes.len());
        }
        opened.bytes.get(start..start + length).unwrap_or_default()
    }
}

fn find_offsets(
    bytes: &Bytes,
    heap: u32,
    rows: usize,
    number_of: impl Fn(ObjectId) -> Option<usize>,
) -> Option<Offsets> {
    if u32::try_from(bytes.len()).is_ok() {
        let mut offsets = vec![0_u32; rows];
        scan(
            bytes,
            heap,
            |from, to| bytes.release(from, to - from),
            |id, start| {
                if let Some(row) = number_of(id) {
                    offsets[row] = start as u32;
                }
            },
        )?;
        Some(Offsets::Small(offsets))
    } else {
        let mut offsets = vec![0_u64; rows];
        scan(
            bytes,
            heap,
            |from, to| bytes.release(from, to - from),
            |id, start| {
                if let Some(row) = number_of(id) {
                    offsets[row] = start as u64;
                }
            },
        )?;
        Some(Offsets::Large(offsets))
    }
}

/// A place in the dump.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn number(&mut self, width: usize) -> Option<u64> {
        let end = self.at.checked_add(width)?;
        let value = self
            .bytes
            .get(self.at..end)?
            .iter()
            .fold(0, |value, &byte| (value << 8) | u64::from(byte));
        self.at = end;
        Some(value)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        self.at = self.at.checked_add(count)?;
        (self.at <= self.bytes.len()).then_some(())
    }
}

/// Call `found` with the address and data offset of every instance and
/// primitive array of heap `heap`, the one the parser read.
/// `passed` is told of each part of the dump that the scan is done with.
fn scan(
    bytes: &[u8],
    heap: u32,
    mut passed: impl FnMut(usize, usize),
    mut found: impl FnMut(ObjectId, usize),
) -> Option<()> {
    let mut released = 0;
    let mut counter = HeapCounter::new(heap.max(1));
    let header = bytes.iter().position(|&byte| byte == 0)?;
    let mut cursor = Cursor {
        bytes,
        at: header + 1,
    };
    let id_size = cursor.number(4)? as usize;
    cursor.skip(8)?;
    while cursor.at < bytes.len() {
        let tag = cursor.number(1)? as u8;
        cursor.skip(4)?;
        let length = cursor.number(4)? as usize;
        match tag {
            TAG_HEAP_DUMP | TAG_HEAP_DUMP_SEGMENT => {
                let end = cursor.at.checked_add(length)?;
                if !counter.dump_record(tag, 0) {
                    cursor.skip(length)?;
                    continue;
                }
                while cursor.at < end {
                    scan_record(&mut cursor, id_size, &mut found)?;
                    if cursor.at - released >= SCAN_WINDOW {
                        passed(released, cursor.at);
                        released = cursor.at;
                    }
                }
                if tag == TAG_HEAP_DUMP {
                    break;
                }
            }
            TAG_HEAP_DUMP_END => {
                counter.end_record();
                cursor.skip(length)?;
            }
            _ => cursor.skip(length)?,
        }
    }
    passed(released, cursor.at);
    Some(())
}

fn scan_record(
    cursor: &mut Cursor<'_>,
    id_size: usize,
    found: &mut impl FnMut(ObjectId, usize),
) -> Option<()> {
    let width = |ty: u8| field_value_size(ty, id_size as u8).map_or(0, usize::from);
    match cursor.number(1)? as u8 {
        SUB_INSTANCE_DUMP => {
            let id = cursor.number(id_size)?;
            cursor.skip(4 + id_size)?;
            let length = cursor.number(4)? as usize;
            found(id, cursor.at);
            cursor.skip(length)
        }
        SUB_PRIM_ARRAY_DUMP => {
            let id = cursor.number(id_size)?;
            cursor.skip(4)?;
            let length = cursor.number(4)? as usize;
            let element = cursor.number(1)? as u8;
            found(id, cursor.at);
            cursor.skip(length.checked_mul(width(element))?)
        }
        SUB_OBJ_ARRAY_DUMP => {
            let id = cursor.number(id_size)?;
            cursor.skip(4)?;
            let length = cursor.number(4)? as usize;
            cursor.skip(id_size)?;
            found(id, cursor.at);
            cursor.skip(length.checked_mul(id_size)?)
        }
        SUB_CLASS_DUMP => {
            // Address, stack, superclass, loader and four more ids, size.
            cursor.skip(7 * id_size + 8)?;
            for _ in 0..cursor.number(2)? {
                cursor.skip(2)?;
                let ty = cursor.number(1)? as u8;
                cursor.skip(width(ty))?;
            }
            for _ in 0..cursor.number(2)? {
                cursor.skip(id_size)?;
                let ty = cursor.number(1)? as u8;
                let size = if ty == field_types::OBJECT {
                    id_size
                } else {
                    width(ty)
                };
                cursor.skip(size)?;
            }
            let fields = cursor.number(2)? as usize;
            cursor.skip(fields * (id_size + 1))
        }
        SUB_ROOT_JNI_GLOBAL => cursor.skip(2 * id_size),
        SUB_ROOT_JNI_LOCAL
        | SUB_ROOT_JAVA_FRAME
        | SUB_ROOT_THREAD_OBJECT
        | SUB_ROOT_JNI_MONITOR => cursor.skip(id_size + 8),
        SUB_ROOT_NATIVE_STACK | SUB_ROOT_THREAD_BLOCK | SUB_HEAP_DUMP_INFO => {
            cursor.skip(id_size + 4)
        }
        SUB_ROOT_STICKY_CLASS
        | SUB_ROOT_MONITOR_USED
        | SUB_ROOT_UNKNOWN
        | SUB_ROOT_INTERNED_STRING
        | SUB_ROOT_FINALIZING
        | SUB_ROOT_DEBUGGER
        | SUB_ROOT_REFERENCE_CLEANUP
        | SUB_ROOT_VM_INTERNAL
        | SUB_ROOT_UNREACHABLE => cursor.skip(id_size),
        SUB_PRIMITIVE_ARRAY_NODATA => cursor.skip(id_size + 9),
        _ => None,
    }
}

/// Values given to objects in tests, by address.
pub(crate) type Held = HashMap<ObjectId, Vec<u8>>;
