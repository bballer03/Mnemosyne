//! The objects of a heap as arrays by object number.
//!
//! An object's number is its place in address order. Its references and field
//! data are a span of one shared array each.

use super::values::{Held, Values};
use super::{ClassId, ObjectId, ObjectKind};
use crate::operation::{stop_asked, until_stopped, OperationPhase, Progress};
use crate::snapshot::column::{self, Column, Stored};
use bytemuck::Pod;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// One object of the heap.
#[derive(Clone, Copy)]
pub struct Object<'a> {
    pub(crate) id: ObjectId,
    pub(crate) class_id: ClassId,
    pub(crate) shallow_size: u64,
    pub(crate) kind: ObjectKind,
    /// The references as addresses, before [`ObjectTable::number_references`].
    pub(crate) references: &'a [ObjectId],
    /// The references as object numbers, after it, with the table that has
    /// their addresses. One of the two lists is empty.
    pub(crate) targets: &'a [u32],
    pub(crate) table: Option<&'a ObjectTable>,
    /// Set for an object made by hand; a table's object asks the table.
    pub(crate) field_data: Option<&'a [u8]>,
    pub(crate) row: u32,
}

impl std::fmt::Debug for Object<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not derived: that would print the whole table.
        f.debug_struct("Object")
            .field("id", &self.id)
            .field("class_id", &self.class_id)
            .field("kind", &self.kind)
            .field("shallow_size", &self.shallow_size)
            .finish_non_exhaustive()
    }
}

impl<'a> Object<'a> {
    pub fn id(self) -> ObjectId {
        self.id
    }

    pub fn class_id(self) -> ClassId {
        self.class_id
    }

    pub fn shallow_size(self) -> u64 {
        self.shallow_size
    }

    pub fn kind(self) -> ObjectKind {
        self.kind
    }

    /// Fields or array elements. Not the class: see
    /// [`crate::snapshot::Snapshot::outgoing`].
    pub fn references(self) -> impl Iterator<Item = ObjectId> + 'a {
        let targets = self.targets.iter().map(move |&target| {
            self.table
                .expect("numbered references come from a table")
                .address(target)
        });
        self.references.iter().copied().chain(targets)
    }

    /// Field values or primitive array content, read from the dump. Empty for
    /// any other object, and if the dump cannot be read.
    pub fn field_data(self) -> &'a [u8] {
        match self.table {
            Some(table) if self.field_data.is_none() => table.data(self.row as usize),
            _ => self.field_data.unwrap_or_default(),
        }
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
impl<'a> From<&'a super::HeapObject> for Object<'a> {
    fn from(object: &'a super::HeapObject) -> Self {
        Self {
            id: object.id,
            class_id: object.class_id,
            shallow_size: object.shallow_size,
            kind: object.kind,
            references: &object.references,
            targets: &[],
            table: None,
            field_data: Some(&object.field_data),
            row: 0,
        }
    }
}

/// Marks a target that is not an object number.
const MISSING: u32 = 1 << 31;

/// Rows that one thread numbers at a time.
const NUMBERED_PER_THREAD: usize = 65_536;

/// The new number of a row that is removed.
const REMOVED: u32 = u32::MAX;

/// Marks a shallow size that is a place in `large_sizes`.
const LARGE: u32 = 1 << 31;

/// One column per property, all indexed by object number.
///
/// The parser adds rows in dump order and then calls [`Self::sort`]; finding an
/// object by address needs that. The columns are not serialized: the index
/// holds them as they are (see [`Self::columns`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ObjectTable {
    #[serde(skip)]
    ids: Column<ObjectId>,
    /// The class of each object, as a place in `class_ids`.
    #[serde(skip)]
    class_numbers: Column<u32>,
    /// The classes that objects have, each once.
    #[serde(skip)]
    class_ids: Column<ClassId>,
    /// A size below [`LARGE`] as it is, any other in `large_sizes`.
    #[serde(skip)]
    shallow_sizes: Column<u32>,
    #[serde(skip)]
    large_sizes: Column<u64>,
    /// [`ObjectKind`]s without their length, packed by [`pack`].
    #[serde(skip)]
    kinds: Column<u16>,
    /// Array lengths, 0 for instances.
    #[serde(skip)]
    lengths: Column<u32>,
    #[serde(skip)]
    reference_starts: Column<u32>,
    /// Empty once numbered: the spans then follow each other, so each ends
    /// where the next one starts.
    #[serde(skip)]
    reference_counts: Column<u32>,
    #[serde(skip)]
    references: Column<ObjectId>,
    /// Once numbered, the spans of `reference_starts` are in here and
    /// `references` is empty. A target with [`MISSING`] set is a place in
    /// `missing`, any other an object number.
    #[serde(skip)]
    targets: Column<u32>,
    /// Addresses that are referenced but have no object.
    #[serde(skip)]
    missing: Column<ObjectId>,
    numbered: bool,
    /// Where field values are read from.
    #[serde(default)]
    pub(crate) values: Values,
    /// Values given to objects in tests; a parsed heap has none.
    #[serde(default)]
    held: Held,
    /// Where the next row's references start.
    #[serde(skip)]
    open: usize,
    /// The place of each class in `class_ids`, while the table is built.
    #[serde(skip)]
    class_places: HashMap<ClassId, u32>,
    /// The object number of each class in `class_ids`, once asked for.
    #[serde(skip)]
    class_objects: OnceLock<Vec<Option<u32>>>,
    /// Who references each object, built when first asked for.
    #[serde(skip)]
    inbound: OnceLock<Inbound>,
}

/// The sources of object `n` are `sources[starts[n]..starts[n + 1]]`.
#[derive(Debug, Clone)]
struct Inbound {
    starts: Vec<u32>,
    sources: Vec<u32>,
}

/// A kind and its array length.
fn pack(kind: ObjectKind) -> (u16, u32) {
    match kind {
        ObjectKind::Instance => (0, 0),
        ObjectKind::ObjectArray { length } => (1, length),
        ObjectKind::PrimitiveArray {
            element_type,
            length,
        } => (2 | u16::from(element_type) << 8, length),
    }
}

fn unpack(kind: u16, length: u32) -> ObjectKind {
    match kind as u8 {
        0 => ObjectKind::Instance,
        1 => ObjectKind::ObjectArray { length },
        _ => ObjectKind::PrimitiveArray {
            element_type: (kind >> 8) as u8,
            length,
        },
    }
}

impl ObjectTable {
    /// Move the columns that the dominator step does not read out of memory,
    /// the largest thing held while it runs. They stay if that cannot be done.
    pub(crate) fn spill(&mut self) {
        let Some(dir) = column::spill_dir() else {
            return;
        };
        let columns: [&mut dyn Stored; 4] = [
            &mut self.ids,
            &mut self.shallow_sizes,
            &mut self.kinds,
            &mut self.lengths,
        ];
        if let Err(err) = column::spill(&dir, columns) {
            tracing::warn!("object columns stay in memory, {}: {err}", dir.display());
        }
    }

    /// Every column, in the order the index holds them.
    pub(crate) fn columns(&self) -> [&dyn Stored; 12] {
        [
            &self.ids,
            &self.class_numbers,
            &self.class_ids,
            &self.shallow_sizes,
            &self.large_sizes,
            &self.kinds,
            &self.lengths,
            &self.reference_starts,
            &self.reference_counts,
            &self.references,
            &self.targets,
            &self.missing,
        ]
    }

    /// [`Self::columns`], to map them from an index.
    pub(crate) fn columns_mut(&mut self) -> [&mut dyn Stored; 12] {
        [
            &mut self.ids,
            &mut self.class_numbers,
            &mut self.class_ids,
            &mut self.shallow_sizes,
            &mut self.large_sizes,
            &mut self.kinds,
            &mut self.lengths,
            &mut self.reference_starts,
            &mut self.reference_counts,
            &mut self.references,
            &mut self.targets,
            &mut self.missing,
        ]
    }

    /// Whether mapped columns fit together: one row per object in each, rows in
    /// address order, and no span or number pointing outside its array.
    pub(crate) fn is_consistent(&self) -> bool {
        let rows = self.ids.len();
        fn spans<S: Copy + Into<u64>>(starts: &[S], counts: &[u32], items: usize) -> bool {
            starts.len() == counts.len()
                && starts.iter().zip(counts).all(|(&start, &count)| {
                    start
                        .into()
                        .checked_add(u64::from(count))
                        .is_some_and(|end| end <= items as u64)
                })
        }
        let references = if self.numbered {
            self.targets.len()
        } else {
            self.references.len()
        };
        self.class_numbers.len() == rows
            && self.shallow_sizes.len() == rows
            && self.kinds.len() == rows
            && self.lengths.len() == rows
            && self.reference_starts.len() == rows
            && self
                .class_numbers
                .iter()
                .all(|&class| (class as usize) < self.class_ids.len())
            && self
                .shallow_sizes
                .iter()
                .all(|&size| size < LARGE || ((size ^ LARGE) as usize) < self.large_sizes.len())
            && self.ids.windows(2).all(|pair| pair[0] < pair[1])
            && if self.numbered {
                self.reference_counts.is_empty()
                    && self
                        .reference_starts
                        .windows(2)
                        .all(|pair| pair[0] <= pair[1])
                    && self
                        .reference_starts
                        .last()
                        .is_none_or(|&start| start as usize <= references)
            } else {
                spans(&self.reference_starts, &self.reference_counts, references)
            }
            && self.targets.iter().all(|&target| {
                if target & MISSING == 0 {
                    (target as usize) < rows
                } else {
                    ((target ^ MISSING) as usize) < self.missing.len()
                }
            })
    }

    /// The addresses, to hold them once if the dominator tree has the same.
    pub(crate) fn ids(&self) -> &[ObjectId] {
        &self.ids
    }

    /// The addresses, for another holder of them. It copies nothing after
    /// [`Self::share_ids`].
    pub(crate) fn id_column(&self) -> Column<ObjectId> {
        self.ids.clone()
    }

    /// Call when no object is added or removed from here on.
    pub(crate) fn share_ids(&mut self) {
        self.ids.share();
    }

    /// The `at`-th reference of row `row`: `None` past the last one,
    /// `Some(None)` if its address has no object.
    pub(crate) fn target(&self, row: usize, at: usize) -> Option<Option<u32>> {
        if self.numbered {
            let target = *self.span_of(&self.targets, row).get(at)?;
            Some((target & MISSING == 0).then_some(target))
        } else {
            let id = *self.span_of(&self.references, row).get(at)?;
            Some(self.number_of(id).map(|number| number as u32))
        }
    }

    fn reference_count(&self, row: usize) -> u32 {
        if !self.numbered {
            return self.reference_counts[row];
        }
        let end = match self.reference_starts.get(row + 1) {
            Some(&next) => next,
            None => place(self.targets.len()),
        };
        end - self.reference_starts[row]
    }

    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }

    /// The number of the class object of row `row`, if its class is known and
    /// has one. Looked up once per class, not once per object.
    pub(crate) fn class_object(&self, row: usize) -> Option<u32> {
        let classes = self.class_objects.get_or_init(|| {
            let number = |&id| {
                // Class id 0 means unknown; object 0 is the system class loader.
                (id != 0)
                    .then(|| self.number_of(id).map(|number| number as u32))
                    .flatten()
            };
            self.class_ids.iter().map(number).collect()
        });
        classes[self.class_numbers[row] as usize]
    }

    /// The objects that row `row` references, its class first, each once.
    pub(crate) fn outbound(&self, row: usize) -> Vec<u32> {
        let mut seen = HashSet::new();
        self.class_object(row)
            .into_iter()
            .chain(self.target_numbers(row))
            .filter(|&number| seen.insert(number))
            .collect()
    }

    /// The rows that reference row `row`, each once, ascending: [`Self::outbound`]
    /// turned around. One pass over all references on the first call. Empty
    /// after a cancel: what was made by then is partial and is not kept.
    pub(crate) fn inbound(&self, row: usize) -> &[u32] {
        let inbound = match self.inbound.get() {
            Some(inbound) => inbound,
            None => {
                if stop_asked() {
                    return &[];
                }
                let made = self.invert();
                if stop_asked() {
                    return &[];
                }
                self.inbound.get_or_init(|| made)
            }
        };
        &inbound.sources[inbound.starts[row] as usize..inbound.starts[row + 1] as usize]
    }

    fn invert(&self) -> Inbound {
        // Two passes over the rows.
        let mut progress = Progress::new(OperationPhase::Analyzing, "objects", 2 * self.len());
        let mut targets = Vec::new();
        let mut each_pair = |visit: &mut dyn FnMut(u32, usize)| {
            for source in until_stopped(0..self.len()) {
                progress.step();
                targets.clear();
                targets.extend(self.class_object(source));
                targets.extend(self.target_numbers(source));
                targets.sort_unstable();
                targets.dedup();
                for &target in &targets {
                    visit(source as u32, target as usize);
                }
            }
        };
        // Count into the place after each row, sum, then fill.
        let mut counts = vec![0usize; self.len() + 1];
        each_pair(&mut |_, target| counts[target + 1] += 1);
        let mut total = 0;
        let mut starts: Vec<u32> = counts
            .into_iter()
            .map(|count| {
                total += count;
                place(total)
            })
            .collect();
        let mut sources = vec![0; total];
        each_pair(&mut |source, target| {
            sources[starts[target] as usize] = source;
            starts[target] += 1;
        });
        // Each start is now its row's end, which is the next row's start.
        starts.rotate_right(1);
        starts[0] = 0;
        progress.finish();
        Inbound { starts, sources }
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Addresses, ascending.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &ObjectId> {
        self.ids.iter()
    }

    /// Objects in address order.
    pub(crate) fn values(&self) -> impl Iterator<Item = Object<'_>> {
        (0..self.len()).map(|row| self.row(row))
    }

    pub(crate) fn number_of(&self, id: ObjectId) -> Option<usize> {
        self.ids.binary_search(&id).ok()
    }

    pub(crate) fn contains_key(&self, id: &ObjectId) -> bool {
        self.number_of(*id).is_some()
    }

    pub(crate) fn get(&self, id: &ObjectId) -> Option<Object<'_>> {
        self.number_of(*id).map(|row| self.row(row))
    }

    pub(crate) fn class_id(&self, row: usize) -> ClassId {
        self.class_ids[self.class_numbers[row] as usize]
    }

    /// The references of every row together.
    pub(crate) fn total_references(&self) -> usize {
        if self.numbered {
            // The spans follow each other.
            self.targets.len()
        } else {
            (0..self.len())
                .map(|row| self.reference_count(row) as usize)
                .sum()
        }
    }

    pub(crate) fn row(&self, row: usize) -> Object<'_> {
        Object {
            id: self.ids[row],
            class_id: self.class_id(row),
            shallow_size: self.shallow_size(row),
            kind: self.kind(row),
            references: if self.numbered {
                &[]
            } else {
                self.span_of(&self.references, row)
            },
            targets: if self.numbered {
                self.span_of(&self.targets, row)
            } else {
                &[]
            },
            table: Some(self),
            field_data: self.held.get(&self.ids[row]).map(Vec::as_slice),
            row: row as u32,
        }
    }

    fn span_of<'a, T>(&self, items: &'a [T], row: usize) -> &'a [T] {
        span(
            items,
            self.reference_starts[row] as usize,
            self.reference_count(row),
        )
    }

    fn data(&self, row: usize) -> &[u8] {
        self.values.read(
            row,
            self.kind(row),
            self.len(),
            self.numbers_in_dump_order(),
        )
    }

    /// The bytes of the elements of the object array at `row`, each an
    /// address of `width` bytes; empty for anything else.
    pub(crate) fn element_bytes(&self, row: usize, width: usize) -> &[u8] {
        let ObjectKind::ObjectArray { length } = self.kind(row) else {
            return &[];
        };
        let number_of = self.numbers_in_dump_order();
        self.values
            .elements(row, length as usize, width, self.len(), number_of)
    }

    /// Whether the dump can be read for values.
    pub(crate) fn values_available(&self) -> bool {
        self.values
            .available(self.len(), self.numbers_in_dump_order())
    }

    /// [`Self::number_of`] for addresses asked for in dump order, which is
    /// mostly address order: the row after the last one is tried first.
    fn numbers_in_dump_order(&self) -> impl Fn(ObjectId) -> Option<usize> + '_ {
        let next = Cell::new(0);
        move |id| {
            let row = if self.ids.get(next.get()) == Some(&id) {
                next.get()
            } else {
                self.number_of(id)?
            };
            next.set(row + 1);
            Some(row)
        }
    }

    /// The address a numbered reference stands for.
    fn address(&self, target: u32) -> ObjectId {
        if target & MISSING == 0 {
            self.ids[target as usize]
        } else {
            self.missing[(target ^ MISSING) as usize]
        }
    }

    /// The numbers of the objects that row `row` references, in order.
    /// References to addresses without an object are left out.
    pub(crate) fn target_numbers(&self, row: usize) -> impl Iterator<Item = u32> + '_ {
        // Not through `row`, which reads every column.
        let (references, targets): (&[ObjectId], &[u32]) = if self.numbered {
            (&[], self.span_of(&self.targets, row))
        } else {
            (self.span_of(&self.references, row), &[])
        };
        let found = references
            .iter()
            .filter_map(|&id| self.number_of(id).map(|number| number as u32));
        let numbered = targets.iter().copied();
        found.chain(numbered.filter(|&target| target & MISSING == 0))
    }

    /// Hold each reference as an object number, half the size of an address.
    /// Call when every object and reference is in.
    ///
    /// Takes seconds on a large heap, so it asks `stop` now and then. After a
    /// yes the table is of no more use: drop it.
    pub(crate) fn number_references(&mut self, stop: impl Fn() -> bool) {
        assert!(!self.numbered, "references are numbered once");
        assert!(self.len() < MISSING as usize, "fewer than 2^31 objects");
        let mut targets = Vec::with_capacity(self.references.len());
        let mut missing = Vec::new();
        let mut missing_places = HashMap::new();
        // Looking an address up is most of the work, so several threads do it,
        // a batch of rows at a time.
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let mut starts = Vec::new();
        for first in (0..self.len()).step_by(threads * NUMBERED_PER_THREAD) {
            if stop() {
                return;
            }
            let end = self.len().min(first + threads * NUMBERED_PER_THREAD);
            // Where the spans of each row and of each thread go.
            starts.clear();
            let mut parts = Vec::with_capacity(threads);
            let mut total = targets.len();
            for row in first..end {
                if (row - first).is_multiple_of(NUMBERED_PER_THREAD) {
                    parts.push(total);
                }
                starts.push(place(total));
                total += self.reference_count(row) as usize;
            }
            parts.push(total);
            let mut rest_of_targets = {
                let done = targets.len();
                targets.resize(total, 0);
                &mut targets[done..]
            };
            let unknown: Vec<Vec<(usize, ObjectId)>> = std::thread::scope(|scope| {
                let workers: Vec<_> = parts
                    .windows(2)
                    .zip((first..end).step_by(NUMBERED_PER_THREAD))
                    .map(|(part, from)| {
                        let (out, rest) =
                            std::mem::take(&mut rest_of_targets).split_at_mut(part[1] - part[0]);
                        rest_of_targets = rest;
                        let table = &*self;
                        let rows = from..end.min(from + NUMBERED_PER_THREAD);
                        scope.spawn(move || table.number_rows(rows, part[0], out))
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|worker| worker.join().expect("numbering does not panic"))
                    .collect()
            });
            // In one thread, so that missing addresses are listed in the order
            // of the references.
            for (at, id) in unknown.into_iter().flatten() {
                targets[at] = *missing_places.entry(id).or_insert_with(|| {
                    missing.push(id);
                    MISSING | (missing.len() - 1) as u32
                });
            }
            self.reference_starts.vec()[first..end].copy_from_slice(&starts);
        }
        self.targets = targets.into();
        self.missing = missing.into();
        self.references = Column::default();
        self.reference_counts = Column::default();
        self.numbered = true;
    }

    /// Write the numbers of what `rows` refer to into `out`, which begins at
    /// reference `at`. Returns the references to addresses without an object.
    fn number_rows(
        &self,
        rows: std::ops::Range<usize>,
        mut at: usize,
        out: &mut [u32],
    ) -> Vec<(usize, ObjectId)> {
        let mut unknown = Vec::new();
        let mut out = out.iter_mut();
        for row in rows {
            for &id in self.span_of(&self.references, row) {
                let slot = out.next().expect("counted above");
                match self.number_of(id) {
                    Some(number) => *slot = number as u32,
                    None => unknown.push((at, id)),
                }
                at += 1;
            }
        }
        unknown
    }

    /// Back to addresses, to change a numbered table in a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    fn unnumber_references(&mut self) {
        let counts: Vec<u32> = (0..self.len())
            .map(|row| self.reference_count(row))
            .collect();
        self.reference_counts = counts.into();
        let targets = std::mem::take(&mut self.targets);
        self.references = targets
            .iter()
            .map(|&t| self.address(t))
            .collect::<Vec<_>>()
            .into();
        self.missing = Column::default();
        self.numbered = false;
    }

    /// A reference of the object that the next [`Self::push`] adds.
    pub(crate) fn push_reference(&mut self, target: ObjectId) {
        debug_assert!(!self.numbered);
        self.references.vec().push(target);
    }

    /// Add an object with the references pushed since the last one.
    pub(crate) fn push(
        &mut self,
        id: ObjectId,
        class_id: ClassId,
        shallow_size: u64,
        kind: ObjectKind,
    ) {
        let references = self.open;
        self.class_objects.take();
        self.inbound.take();
        self.ids.vec().push(id);
        let class = self.class_number(class_id);
        self.class_numbers.vec().push(class);
        let size = self.packed_size(shallow_size);
        self.shallow_sizes.vec().push(size);
        let (kind, length) = pack(kind);
        self.kinds.vec().push(kind);
        self.lengths.vec().push(length);
        self.reference_starts.vec().push(place(references));
        let added = count(self.references.len() - references);
        self.reference_counts.vec().push(added);
        self.open = self.references.len();
    }

    /// The place of a class in `class_ids`, which it is added to if need be.
    fn class_number(&mut self, class_id: ClassId) -> u32 {
        if self.class_places.len() != self.class_ids.len() {
            // A loaded table has the classes but not their places.
            self.class_places = self.class_ids.iter().copied().zip(0..).collect();
        }
        let next = count(self.class_ids.len());
        let number = *self.class_places.entry(class_id).or_insert(next);
        if number == next {
            self.class_ids.vec().push(class_id);
        }
        number
    }

    fn packed_size(&mut self, size: u64) -> u32 {
        match u32::try_from(size) {
            Ok(size) if size < LARGE => size,
            _ => {
                let large = self.large_sizes.vec();
                large.push(size);
                LARGE | count(large.len() - 1)
            }
        }
    }

    pub(crate) fn shallow_size(&self, row: usize) -> u64 {
        let size = self.shallow_sizes[row];
        if size < LARGE {
            u64::from(size)
        } else {
            self.large_sizes[(size ^ LARGE) as usize]
        }
    }

    /// Number the objects by address. Of two records for one address, the
    /// later one stays.
    pub(crate) fn sort(&mut self) {
        let Some(first_out) = self.ids.windows(2).position(|pair| pair[0] >= pair[1]) else {
            return;
        };
        if self.merge_tail(first_out + 1) {
            return;
        }
        let rows = u32::try_from(self.len()).expect("fewer than 2^32 objects");
        let mut order: Vec<u32> = (0..rows).collect();
        // Stable, so records of one address keep their dump order.
        order.sort_by_key(|&row| self.ids[row as usize]);
        let mut kept = 0;
        for index in 0..order.len() {
            let id = self.ids[order[index] as usize];
            let replaced = order
                .get(index + 1)
                .is_some_and(|&next| self.ids[next as usize] == id);
            if !replaced {
                order[kept] = order[index];
                kept += 1;
            }
        }
        order.truncate(kept);
        self.move_rows(&Rows::Ordered(&order));
    }

    /// Sort a table that is in order up to row `sorted`, without a copy of any
    /// column: the class objects are added that way. False, with nothing done,
    /// if too many rows follow or an address is there twice.
    fn merge_tail(&mut self, sorted: usize) -> bool {
        if self.len() - sorted > self.len() / 8 {
            return false;
        }
        let mut tail: Vec<u32> = (sorted as u32..self.len() as u32).collect();
        tail.sort_by_key(|&row| self.ids[row as usize]);
        let twice = |pair: &[u32]| self.ids[pair[0] as usize] == self.ids[pair[1] as usize];
        if tail.windows(2).any(twice) {
            return false;
        }
        let places: Result<Vec<usize>, _> = tail
            .iter()
            .map(
                |&row| match self.ids[..sorted].binary_search(&self.ids[row as usize]) {
                    Ok(_) => Err(()),
                    Err(place) => Ok(place),
                },
            )
            .collect();
        let Ok(places) = places else {
            return false;
        };
        self.move_rows(&Rows::Merged {
            tail: &tail,
            places: &places,
        });
        true
    }

    /// Move the rows of every column that has one entry per object.
    fn move_rows(&mut self, rows: &Rows) {
        self.class_objects.take();
        self.inbound.take();
        rows.apply(&mut self.ids);
        rows.apply(&mut self.class_numbers);
        rows.apply(&mut self.shallow_sizes);
        rows.apply(&mut self.kinds);
        rows.apply(&mut self.lengths);
        rows.apply(&mut self.reference_starts);
        if !self.numbered {
            rows.apply(&mut self.reference_counts);
        }
    }

    /// Remove the objects at `ids`, which are ascending, and what they held.
    pub(crate) fn remove_all(&mut self, ids: &[ObjectId]) {
        if ids.is_empty() {
            return;
        }
        let mut removed = ids.iter().peekable();
        let mut new_numbers = vec![REMOVED; self.len()];
        let mut kept = 0;
        for (row, id) in self.ids.iter().enumerate() {
            while removed.next_if(|&gone| gone < id).is_some() {}
            if removed.peek() != Some(&id) {
                new_numbers[row] = kept;
                kept += 1;
            }
        }
        if self.numbered {
            self.keep_targets(&new_numbers);
        }
        self.move_rows(&Rows::Kept(&new_numbers));
        if !self.numbered {
            compact(
                self.references.vec(),
                self.reference_starts.vec(),
                &self.reference_counts,
            );
        }
        self.open = self.references.len();
    }

    /// Drop the targets of the rows that go, and renumber those that stay,
    /// where they are. Call before the rows move: a span ends where the next
    /// one starts, and each new start is left at the old row.
    fn keep_targets(&mut self, new_numbers: &[u32]) {
        let starts = self.reference_starts.vec();
        let targets = self.targets.vec();
        let mut written = 0;
        for (row, &new) in new_numbers.iter().enumerate() {
            if new == REMOVED {
                continue;
            }
            let from = starts[row] as usize;
            let to = starts
                .get(row + 1)
                .map_or(targets.len(), |&next| next as usize);
            targets.copy_within(from..to, written);
            starts[row] = place(written);
            written += to - from;
        }
        targets.truncate(written);
        targets.shrink_to_fit();
        // What stays never references what goes, so every target it holds
        // has a new number.
        for target in targets.iter_mut().filter(|t| **t & MISSING == 0) {
            *target = new_numbers[*target as usize];
        }
    }

    pub(crate) fn kind(&self, row: usize) -> ObjectKind {
        unpack(self.kinds[row], self.lengths[row])
    }

    pub(crate) fn set_class(&mut self, row: usize, class_id: ClassId) {
        let class = self.class_number(class_id);
        self.class_numbers.vec()[row] = class;
    }

    /// Every class of the table. [`Self::class_place`] is a place in it.
    pub(crate) fn class_list(&self) -> &[ClassId] {
        &self.class_ids
    }

    pub(crate) fn class_place(&self, row: usize) -> usize {
        self.class_numbers[row] as usize
    }

    pub(crate) fn set_shallow_size(&mut self, row: usize, size: u64) {
        let size = self.packed_size(size);
        self.shallow_sizes.vec()[row] = size;
    }

    /// Add references after those the object has.
    pub(crate) fn extend_references(
        &mut self,
        row: usize,
        targets: impl IntoIterator<Item = ObjectId>,
    ) {
        debug_assert!(!self.numbered);
        let start = self.reference_starts[row] as usize;
        let end = start + self.reference_counts[row] as usize;
        // Only the last span of the array can grow in place.
        let references = self.references.vec();
        let mut first = start;
        if end != references.len() {
            first = references.len();
            references.extend_from_within(start..end);
        }
        references.extend(targets);
        let held = count(references.len() - first);
        self.reference_starts.vec()[row] = place(first);
        self.reference_counts.vec()[row] = held;
        self.open = self.references.len();
    }

    /// Add or replace one object, keeping the address order.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn insert(&mut self, id: ObjectId, object: super::HeapObject) {
        assert_eq!(id, object.id, "an object is stored at its own address");
        if self.numbered {
            self.unnumber_references();
        }
        self.values.forget_rows();
        let found = self.ids.binary_search(&id);
        // Not saved with the table, so a loaded one does not have it yet.
        self.open = self.references.len();
        for &target in &object.references {
            self.push_reference(target);
        }
        if object.field_data.is_empty() {
            self.held.remove(&id);
        } else {
            self.held.insert(id, object.field_data);
        }
        self.push(id, object.class_id, object.shallow_size, object.kind);
        let last = self.len() - 1;
        // An object above all others is in its place: no row moves.
        if found == Err(last) {
            return;
        }
        let mut order: Vec<u32> = (0..last as u32).collect();
        match found {
            Ok(row) => order[row] = last as u32,
            Err(row) => order.insert(row, last as u32),
        }
        self.move_rows(&Rows::Ordered(&order));
    }
}

/// Where [`ObjectTable::move_rows`] takes each row. None of the ways holds a
/// second copy of the column, except `Ordered`.
enum Rows<'a> {
    /// The rows listed, in that order.
    Ordered(&'a [u32]),
    /// Each row to its new number, which is not above the old one, or gone.
    Kept(&'a [u32]),
    /// The last rows, listed in `tail`, each before the row at its place.
    /// Places are ascending and count the rows before the tail.
    Merged {
        tail: &'a [u32],
        places: &'a [usize],
    },
}

impl Rows<'_> {
    fn apply<T: Pod>(&self, column: &mut Column<T>) {
        match *self {
            Self::Ordered(order) => {
                let gathered: Vec<T> = order.iter().map(|&row| column[row as usize]).collect();
                *column = gathered.into();
            }
            Self::Kept(new_numbers) => {
                let items = column.vec();
                let mut kept = 0;
                for (row, &new) in new_numbers.iter().enumerate() {
                    if new != REMOVED {
                        items[kept] = items[row];
                        kept += 1;
                    }
                }
                items.truncate(kept);
                items.shrink_to_fit();
            }
            Self::Merged { tail, places } => {
                let items = column.vec();
                let moved: Vec<T> = tail.iter().map(|&row| items[row as usize]).collect();
                let mut end = items.len() - tail.len();
                for (index, &place) in places.iter().enumerate().rev() {
                    items.copy_within(place..end, place + index + 1);
                    items[place + index] = moved[index];
                    end = place;
                }
            }
        }
    }
}

fn span<T>(items: &[T], start: usize, count: u32) -> &[T] {
    &items[start..start + count as usize]
}

/// A heap has fewer than 2^32 references, as the dominator tree also needs.
fn place(start: usize) -> u32 {
    u32::try_from(start).expect("fewer than 2^32 references")
}

/// Java arrays and class dumps are far below 2^32 entries.
fn count(length: usize) -> u32 {
    u32::try_from(length).expect("fewer than 2^32 entries in one object")
}

/// Copy the spans in use into a new array, in row order.
fn compact<T: Copy, S>(items: &mut Vec<T>, starts: &mut [S], counts: &[u32])
where
    S: Copy + TryInto<usize> + TryFrom<usize>,
{
    let total = counts.iter().map(|&count| count as usize).sum();
    let mut kept = Vec::with_capacity(total);
    for (start, &count) in starts.iter_mut().zip(counts) {
        let from: usize = (*start).try_into().ok().expect("a place in the array");
        // Spans only move down, so the new start fits where the old one did.
        *start = S::try_from(kept.len())
            .ok()
            .expect("not past the old start");
        kept.extend_from_slice(&items[from..from + count as usize]);
    }
    *items = kept;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_rows_added_out_of_order_are_merged_in() {
        let mut table = ObjectTable::default();
        let sorted: Vec<ObjectId> = (1..=20).map(|n| n * 10).collect();
        for &id in &sorted {
            add(&mut table, id, &[id + 1]);
        }
        add(&mut table, 105, &[7, 8]);
        add(&mut table, 5, &[]);
        table.sort();

        let mut expected = sorted.clone();
        expected.extend([5, 105]);
        expected.sort();
        assert_eq!(table.keys().copied().collect::<Vec<_>>(), expected);
        for &id in &sorted {
            assert_eq!(table.get(&id).unwrap().references, [id + 1]);
            assert_eq!(table.get(&id).unwrap().shallow_size, id);
        }
        assert_eq!(table.get(&105).unwrap().references, [7, 8]);
        assert_eq!(table.get(&105).unwrap().field_data(), [105]);
        assert!(table.get(&5).unwrap().references.is_empty());
    }

    #[test]
    fn numbering_keeps_the_references_of_rows_numbered_by_different_threads() {
        // More than one batch on any machine of up to 3 cores, and several
        // threads on any with more. Every seventh row refers to a missing
        // address, and each address is missing from two rows far apart.
        let rows = 3 * NUMBERED_PER_THREAD as u64 + 5;
        let gone = |n: u64| 1_000_000_000 + n % 100;
        let wanted = |n: u64| {
            let next = (n % rows + 1) * 10;
            if n.is_multiple_of(7) {
                vec![next, gone(n)]
            } else {
                vec![next]
            }
        };
        let mut table = ObjectTable::default();
        for n in 1..=rows {
            add(&mut table, n * 10, &wanted(n));
        }
        table.number_references(|| false);

        for n in 1..=rows {
            let object = table.get(&(n * 10)).unwrap();
            assert_eq!(object.references().collect::<Vec<_>>(), wanted(n));
        }
        // Each missing address once, in the order of the references.
        let mut first_seen: Vec<ObjectId> = (1..=100).map(|i| gone(i * 7)).collect();
        first_seen.dedup();
        assert_eq!(table.missing[..], first_seen[..]);
    }

    #[test]
    fn removing_from_a_numbered_table_renumbers_what_stays() {
        let mut table = ObjectTable::default();
        add(&mut table, 10, &[30, 99]);
        add(&mut table, 20, &[10, 30]);
        add(&mut table, 30, &[40]);
        add(&mut table, 40, &[10]);
        table.number_references(|| false);
        table.remove_all(&[20]);

        assert_eq!(table.keys().copied().collect::<Vec<_>>(), [10, 30, 40]);
        let references = |id| table.get(&id).unwrap().references().collect::<Vec<_>>();
        assert_eq!(references(10), [30, 99]);
        assert_eq!(references(30), [40]);
        assert_eq!(references(40), [10]);
    }

    #[test]
    fn a_cancelled_first_question_about_inbounds_keeps_nothing() {
        use crate::operation::{
            cancellable, CancellationToken, OperationObserver, OperationProgressSnapshot,
        };

        struct Cancelled(CancellationToken);
        impl OperationObserver for Cancelled {
            fn progress(&self, _event: OperationProgressSnapshot) {}
            fn is_cancelled(&self) -> bool {
                self.0.is_cancelled()
            }
        }

        let mut table = ObjectTable::default();
        add(&mut table, 10, &[20]);
        add(&mut table, 20, &[]);
        table.number_references(|| false);

        let token = CancellationToken::new();
        token.cancel();
        let cancelled = cancellable(std::sync::Arc::new(Cancelled(token)), || {
            table.inbound(1).len()
        });
        assert!(cancelled.is_err());
        assert_eq!(table.inbound(1), [0]);
    }

    #[test]
    fn inbound_is_outbound_turned_around_with_each_pair_once() {
        let mut table = ObjectTable::default();
        add(&mut table, 10, &[20, 99, 20, 30]);
        add(&mut table, 20, &[30]);
        add(&mut table, 30, &[]);
        // 40 is an instance of the class object 10; the class of the others
        // has no object.
        table.push(40, 10, 0, ObjectKind::Instance);
        table.number_references(|| false);
        assert_eq!(table.outbound(0), [1, 2]);
        assert_eq!(table.outbound(3), [0]);
        assert_eq!(table.inbound(0), [3]);
        assert_eq!(table.inbound(1), [0]);
        assert_eq!(table.inbound(2), [0, 1]);
    }

    fn add(table: &mut ObjectTable, id: ObjectId, references: &[ObjectId]) {
        for &target in references {
            table.push_reference(target);
        }
        table.held.insert(id, vec![id as u8]);
        table.push(id, 1, id, ObjectKind::Instance);
    }

    #[test]
    fn rows_are_numbered_by_address_and_the_later_record_stays() {
        let mut table = ObjectTable::default();
        add(&mut table, 30, &[1]);
        add(&mut table, 10, &[2, 3]);
        add(&mut table, 30, &[4]);
        add(&mut table, 20, &[]);
        table.sort();
        assert_eq!(table.keys().copied().collect::<Vec<_>>(), [10, 20, 30]);
        assert_eq!(table.get(&30).unwrap().references, [4]);
        assert_eq!(table.get(&10).unwrap().references, [2, 3]);
        assert_eq!(table.get(&10).unwrap().field_data(), [10]);
    }

    #[test]
    fn numbered_references_keep_their_addresses() {
        let mut table = ObjectTable::default();
        add(&mut table, 10, &[30, 99, 30]);
        add(&mut table, 20, &[10]);
        add(&mut table, 30, &[10]);
        table.number_references(|| false);
        table.remove_all(&[20]);
        let first = table.get(&10).unwrap();
        assert_eq!(first.references().collect::<Vec<_>>(), [30, 99, 30]);
        assert_eq!(table.target_numbers(0).collect::<Vec<_>>(), [1, 1]);
        assert_eq!(table.target_numbers(1).collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn classes_sizes_and_kinds_are_read_back_as_they_were_added() {
        let kind = ObjectKind::PrimitiveArray {
            element_type: 11,
            length: u32::MAX,
        };
        let mut table = ObjectTable::default();
        table.push(20, 7, u64::MAX, kind);
        table.push(10, 9, u64::from(LARGE) - 1, ObjectKind::Instance);
        table.push(
            30,
            7,
            u64::from(LARGE),
            ObjectKind::ObjectArray { length: 3 },
        );
        table.sort();
        table.set_class(0, 7);
        table.set_shallow_size(0, 8);
        let read: Vec<_> = table
            .values()
            .map(|object| (object.class_id(), object.shallow_size(), object.kind()))
            .collect();
        assert_eq!(
            read,
            [
                (7, 8, ObjectKind::Instance),
                (7, u64::MAX, kind),
                (7, 1 << 31, ObjectKind::ObjectArray { length: 3 }),
            ]
        );
        assert!(table.is_consistent());
    }

    #[test]
    fn extended_and_removed_objects_keep_their_own_spans() {
        let mut table = ObjectTable::default();
        add(&mut table, 10, &[1]);
        add(&mut table, 20, &[2]);
        add(&mut table, 30, &[3]);
        table.extend_references(0, [4, 5]);
        table.remove_all(&[20]);
        assert_eq!(table.get(&10).unwrap().references, [1, 4, 5]);
        assert_eq!(table.get(&30).unwrap().references, [3]);
        assert_eq!(table.get(&30).unwrap().field_data(), [30]);
        assert!(table.get(&20).is_none());
        assert_eq!(table.references.len(), 4);
    }
}
