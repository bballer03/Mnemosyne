//! The objects of a heap as arrays by object number.
//!
//! An object's number is its place in address order. Its references and field
//! data are a span of one shared array each.

use super::{ClassId, ObjectId, ObjectKind};
use crate::snapshot::column::{Column, Stored};
use bytemuck::Pod;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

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
    pub(crate) field_data: &'a [u8],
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

    /// Field values or primitive array content. Empty if it was not retained.
    pub fn field_data(self) -> &'a [u8] {
        self.field_data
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
            field_data: &object.field_data,
        }
    }
}

/// Marks a target that is not an object number.
const MISSING: u32 = 1 << 31;

/// One column per property, all indexed by object number.
///
/// The parser adds rows in dump order and then calls [`Self::sort`]; finding an
/// object by address needs that. The columns are not serialized: the index
/// holds them as they are (see [`Self::columns`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ObjectTable {
    #[serde(skip)]
    ids: Column<ObjectId>,
    #[serde(skip)]
    class_ids: Column<ClassId>,
    #[serde(skip)]
    shallow_sizes: Column<u64>,
    /// [`ObjectKind`]s, packed by [`pack`].
    #[serde(skip)]
    kinds: Column<u64>,
    #[serde(skip)]
    reference_starts: Column<u64>,
    #[serde(skip)]
    reference_counts: Column<u32>,
    /// Empty, like `data_counts`, if no object has data.
    #[serde(skip)]
    data_starts: Column<u64>,
    #[serde(skip)]
    data_counts: Column<u32>,
    #[serde(skip)]
    references: Column<ObjectId>,
    #[serde(skip)]
    data: Column<u8>,
    /// Once numbered, the spans of `reference_starts` are in here and
    /// `references` is empty. A target with [`MISSING`] set is a place in
    /// `missing`, any other an object number.
    #[serde(skip)]
    targets: Column<u32>,
    /// Addresses that are referenced but have no object.
    #[serde(skip)]
    missing: Column<ObjectId>,
    numbered: bool,
    /// Where the next row's references and data start.
    #[serde(skip)]
    open: (usize, usize),
}

fn pack(kind: ObjectKind) -> u64 {
    match kind {
        ObjectKind::Instance => 0,
        ObjectKind::ObjectArray { length } => 1 | u64::from(length) << 32,
        ObjectKind::PrimitiveArray {
            element_type,
            length,
        } => 2 | u64::from(element_type) << 8 | u64::from(length) << 32,
    }
}

fn unpack(kind: u64) -> ObjectKind {
    let length = (kind >> 32) as u32;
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
    /// Every column, in the order the index holds them.
    pub(crate) fn columns(&self) -> [&dyn Stored; 12] {
        [
            &self.ids,
            &self.class_ids,
            &self.shallow_sizes,
            &self.kinds,
            &self.reference_starts,
            &self.reference_counts,
            &self.data_starts,
            &self.data_counts,
            &self.references,
            &self.data,
            &self.targets,
            &self.missing,
        ]
    }

    /// [`Self::columns`], to map them from an index.
    pub(crate) fn columns_mut(&mut self) -> [&mut dyn Stored; 12] {
        [
            &mut self.ids,
            &mut self.class_ids,
            &mut self.shallow_sizes,
            &mut self.kinds,
            &mut self.reference_starts,
            &mut self.reference_counts,
            &mut self.data_starts,
            &mut self.data_counts,
            &mut self.references,
            &mut self.data,
            &mut self.targets,
            &mut self.missing,
        ]
    }

    /// Whether mapped columns fit together: one row per object in each, rows in
    /// address order, and no span or number pointing outside its array.
    pub(crate) fn is_consistent(&self) -> bool {
        let rows = self.ids.len();
        let spans = |starts: &[u64], counts: &[u32], items: usize| {
            starts.len() == rows
                && counts.len() == rows
                && starts.iter().zip(counts).all(|(&start, &count)| {
                    start
                        .checked_add(u64::from(count))
                        .is_some_and(|end| end <= items as u64)
                })
        };
        let references = if self.numbered {
            self.targets.len()
        } else {
            self.references.len()
        };
        self.class_ids.len() == rows
            && self.shallow_sizes.len() == rows
            && self.kinds.len() == rows
            && self.ids.windows(2).all(|pair| pair[0] < pair[1])
            && spans(&self.reference_starts, &self.reference_counts, references)
            && (self.data.is_empty() && self.data_starts.is_empty() && self.data_counts.is_empty()
                || spans(&self.data_starts, &self.data_counts, self.data.len()))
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

    pub(crate) fn len(&self) -> usize {
        self.ids.len()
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

    pub(crate) fn row(&self, row: usize) -> Object<'_> {
        Object {
            id: self.ids[row],
            class_id: self.class_ids[row],
            shallow_size: self.shallow_sizes[row],
            kind: unpack(self.kinds[row]),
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
            field_data: match self.data_starts.get(row) {
                Some(&start) => span(&self.data, start, self.data_counts[row]),
                None => &[],
            },
        }
    }

    fn span_of<'a, T>(&self, items: &'a [T], row: usize) -> &'a [T] {
        span(
            items,
            self.reference_starts[row],
            self.reference_counts[row],
        )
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
        let object = self.row(row);
        let found = object
            .references
            .iter()
            .filter_map(|&id| self.number_of(id).map(|number| number as u32));
        let numbered = object.targets.iter().copied();
        found.chain(numbered.filter(|&target| target & MISSING == 0))
    }

    /// Hold each reference as an object number, half the size of an address.
    /// Call when every object and reference is in.
    pub(crate) fn number_references(&mut self) {
        assert!(!self.numbered, "references are numbered once");
        assert!(self.len() < MISSING as usize, "fewer than 2^31 objects");
        let mut targets = Vec::with_capacity(self.references.len());
        let mut missing = Vec::new();
        let mut missing_places = HashMap::new();
        for row in 0..self.len() {
            let start = targets.len();
            for &id in self.span_of(&self.references, row) {
                targets.push(match self.number_of(id) {
                    Some(number) => number as u32,
                    None => *missing_places.entry(id).or_insert_with(|| {
                        missing.push(id);
                        MISSING | (missing.len() - 1) as u32
                    }),
                });
            }
            self.reference_starts.vec()[row] = start as u64;
        }
        self.targets = targets.into();
        self.missing = missing.into();
        self.references = Column::default();
        self.numbered = true;
    }

    /// Back to addresses, to change a numbered table in a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    fn unnumber_references(&mut self) {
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

    /// Field data of the object that the next [`Self::push`] adds.
    pub(crate) fn push_data(&mut self, bytes: &[u8]) {
        self.data.vec().extend_from_slice(bytes);
    }

    /// Add an object with the references and data pushed since the last one.
    pub(crate) fn push(
        &mut self,
        id: ObjectId,
        class_id: ClassId,
        shallow_size: u64,
        kind: ObjectKind,
    ) {
        let (references, data) = self.open;
        self.ids.vec().push(id);
        self.class_ids.vec().push(class_id);
        self.shallow_sizes.vec().push(shallow_size);
        self.kinds.vec().push(pack(kind));
        self.reference_starts.vec().push(references as u64);
        let added = count(self.references.len() - references);
        self.reference_counts.vec().push(added);
        if !self.data.is_empty() {
            // The rows before the first one with data have none.
            let earlier = self.ids.len() - 1;
            self.data_starts.vec().resize(earlier, 0);
            self.data_counts.vec().resize(earlier, 0);
            self.data_starts.vec().push(data as u64);
            let added = count(self.data.len() - data);
            self.data_counts.vec().push(added);
        }
        self.open = (self.references.len(), self.data.len());
    }

    /// Number the objects by address. Of two records for one address, the
    /// later one stays.
    pub(crate) fn sort(&mut self) {
        if self.ids.windows(2).all(|pair| pair[0] < pair[1]) {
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
        self.select(&order);
    }

    /// Keep the rows listed, in that order.
    fn select(&mut self, order: &[u32]) {
        fn gather<T: Pod>(column: &mut Column<T>, order: &[u32]) {
            let gathered: Vec<T> = order.iter().map(|&row| column[row as usize]).collect();
            *column = gathered.into();
        }
        gather(&mut self.ids, order);
        gather(&mut self.class_ids, order);
        gather(&mut self.shallow_sizes, order);
        gather(&mut self.kinds, order);
        gather(&mut self.reference_starts, order);
        gather(&mut self.reference_counts, order);
        if !self.data_starts.is_empty() {
            gather(&mut self.data_starts, order);
            gather(&mut self.data_counts, order);
        }
    }

    /// Remove the objects at `ids`, which are ascending, and what they held.
    pub(crate) fn remove_all(&mut self, ids: &[ObjectId]) {
        if ids.is_empty() {
            return;
        }
        let mut removed = ids.iter().peekable();
        let mut order = Vec::with_capacity(self.len());
        for (row, id) in self.ids.iter().enumerate() {
            while removed.next_if(|&gone| gone < id).is_some() {}
            if removed.peek() != Some(&id) {
                order.push(row as u32);
            }
        }
        // What stays never references what goes, so every target it holds
        // has a new number.
        let mut new_numbers = vec![u32::MAX; if self.numbered { self.len() } else { 0 }];
        if self.numbered {
            for (new, &old) in order.iter().enumerate() {
                new_numbers[old as usize] = new as u32;
            }
        }
        self.select(&order);
        if self.numbered {
            compact(
                self.targets.vec(),
                self.reference_starts.vec(),
                &self.reference_counts,
            );
            for target in self.targets.vec().iter_mut().filter(|t| **t & MISSING == 0) {
                *target = new_numbers[*target as usize];
            }
        } else {
            compact(
                self.references.vec(),
                self.reference_starts.vec(),
                &self.reference_counts,
            );
        }
        compact(self.data.vec(), self.data_starts.vec(), &self.data_counts);
        self.open = (self.references.len(), self.data.len());
    }

    pub(crate) fn id(&self, row: usize) -> ObjectId {
        self.ids[row]
    }

    pub(crate) fn kind(&self, row: usize) -> ObjectKind {
        unpack(self.kinds[row])
    }

    pub(crate) fn set_class(&mut self, row: usize, class_id: ClassId) {
        self.class_ids.vec()[row] = class_id;
    }

    pub(crate) fn set_shallow_size(&mut self, row: usize, size: u64) {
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
        self.reference_starts.vec()[row] = first as u64;
        self.reference_counts.vec()[row] = held;
        self.open.0 = self.references.len();
    }

    /// Add or replace one object, keeping the address order.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn insert(&mut self, id: ObjectId, object: super::HeapObject) {
        assert_eq!(id, object.id, "an object is stored at its own address");
        if self.numbered {
            self.unnumber_references();
        }
        let found = self.ids.binary_search(&id);
        // Not saved with the table, so a loaded one does not have it yet.
        self.open = (self.references.len(), self.data.len());
        for &target in &object.references {
            self.push_reference(target);
        }
        self.push_data(&object.field_data);
        self.push(id, object.class_id, object.shallow_size, object.kind);
        let last = self.len() - 1;
        let mut order: Vec<u32> = (0..last as u32).collect();
        match found {
            Ok(row) => order[row] = last as u32,
            Err(row) if row < last => order.insert(row, last as u32),
            Err(_) => return,
        }
        self.select(&order);
    }
}

fn span<T>(items: &[T], start: u64, count: u32) -> &[T] {
    &items[start as usize..start as usize + count as usize]
}

/// Java arrays and class dumps are far below 2^32 entries.
fn count(length: usize) -> u32 {
    u32::try_from(length).expect("fewer than 2^32 entries in one object")
}

/// Copy the spans in use into a new array, in row order.
fn compact<T: Copy>(items: &mut Vec<T>, starts: &mut [u64], counts: &[u32]) {
    let total = counts.iter().map(|&count| count as usize).sum();
    let mut kept = Vec::with_capacity(total);
    for (start, &count) in starts.iter_mut().zip(counts) {
        let from = *start as usize;
        *start = kept.len() as u64;
        kept.extend_from_slice(&items[from..from + count as usize]);
    }
    *items = kept;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(table: &mut ObjectTable, id: ObjectId, references: &[ObjectId]) {
        for &target in references {
            table.push_reference(target);
        }
        table.push_data(&[id as u8]);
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
        assert_eq!(table.get(&10).unwrap().field_data, [10]);
    }

    #[test]
    fn numbered_references_keep_their_addresses() {
        let mut table = ObjectTable::default();
        add(&mut table, 10, &[30, 99, 30]);
        add(&mut table, 20, &[10]);
        add(&mut table, 30, &[10]);
        table.number_references();
        table.remove_all(&[20]);
        let first = table.get(&10).unwrap();
        assert_eq!(first.references().collect::<Vec<_>>(), [30, 99, 30]);
        assert_eq!(table.target_numbers(0).collect::<Vec<_>>(), [1, 1]);
        assert_eq!(table.target_numbers(1).collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn data_spans_are_held_only_once_an_object_has_data() {
        let mut table = ObjectTable::default();
        table.push(10, 1, 8, ObjectKind::Instance);
        assert!(table.data_starts.is_empty() && table.is_consistent());
        add(&mut table, 20, &[]);
        table.push(30, 1, 8, ObjectKind::Instance);
        assert!(table.is_consistent());
        assert_eq!(table.get(&10).unwrap().field_data, [0u8; 0]);
        assert_eq!(table.get(&20).unwrap().field_data, [20]);
        assert_eq!(table.get(&30).unwrap().field_data, [0u8; 0]);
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
        assert_eq!(table.get(&30).unwrap().field_data, [30]);
        assert!(table.get(&20).is_none());
        assert_eq!(table.references.len(), 4);
    }
}
