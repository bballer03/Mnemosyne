//! The objects of a heap as arrays by object number.
//!
//! An object's number is its place in address order. Its references and field
//! data are a span of one shared array each.

use super::{ClassId, ObjectId, ObjectKind};
use serde::{Deserialize, Serialize};

/// One object of the heap.
#[derive(Debug, Clone, Copy)]
pub struct Object<'a> {
    pub(crate) id: ObjectId,
    pub(crate) class_id: ClassId,
    pub(crate) shallow_size: u64,
    pub(crate) kind: ObjectKind,
    pub(crate) references: &'a [ObjectId],
    pub(crate) field_data: &'a [u8],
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
        self.references.iter().copied()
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
            field_data: &object.field_data,
        }
    }
}

/// One column per property, all indexed by object number.
///
/// The parser adds rows in dump order and then calls [`Self::sort`]; finding an
/// object by address needs that.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ObjectTable {
    ids: Vec<ObjectId>,
    class_ids: Vec<ClassId>,
    shallow_sizes: Vec<u64>,
    kinds: Vec<ObjectKind>,
    reference_starts: Vec<u64>,
    reference_counts: Vec<u32>,
    data_starts: Vec<u64>,
    data_counts: Vec<u32>,
    references: Vec<ObjectId>,
    data: Vec<u8>,
    /// Where the next row's references and data start.
    #[serde(skip)]
    open: (usize, usize),
}

impl ObjectTable {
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

    fn row(&self, row: usize) -> Object<'_> {
        Object {
            id: self.ids[row],
            class_id: self.class_ids[row],
            shallow_size: self.shallow_sizes[row],
            kind: self.kinds[row],
            references: span(
                &self.references,
                self.reference_starts[row],
                self.reference_counts[row],
            ),
            field_data: span(&self.data, self.data_starts[row], self.data_counts[row]),
        }
    }

    /// A reference of the object that the next [`Self::push`] adds.
    pub(crate) fn push_reference(&mut self, target: ObjectId) {
        self.references.push(target);
    }

    /// Field data of the object that the next [`Self::push`] adds.
    pub(crate) fn push_data(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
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
        self.ids.push(id);
        self.class_ids.push(class_id);
        self.shallow_sizes.push(shallow_size);
        self.kinds.push(kind);
        self.reference_starts.push(references as u64);
        self.reference_counts
            .push(count(self.references.len() - references));
        self.data_starts.push(data as u64);
        self.data_counts.push(count(self.data.len() - data));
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
        fn gather<T: Copy>(column: &mut Vec<T>, order: &[u32]) {
            *column = order.iter().map(|&row| column[row as usize]).collect();
        }
        gather(&mut self.ids, order);
        gather(&mut self.class_ids, order);
        gather(&mut self.shallow_sizes, order);
        gather(&mut self.kinds, order);
        gather(&mut self.reference_starts, order);
        gather(&mut self.reference_counts, order);
        gather(&mut self.data_starts, order);
        gather(&mut self.data_counts, order);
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
        self.select(&order);
        compact(
            &mut self.references,
            &mut self.reference_starts,
            &self.reference_counts,
        );
        compact(&mut self.data, &mut self.data_starts, &self.data_counts);
        self.open = (self.references.len(), self.data.len());
    }

    pub(crate) fn id(&self, row: usize) -> ObjectId {
        self.ids[row]
    }

    pub(crate) fn kind(&self, row: usize) -> ObjectKind {
        self.kinds[row]
    }

    pub(crate) fn set_class(&mut self, row: usize, class_id: ClassId) {
        self.class_ids[row] = class_id;
    }

    pub(crate) fn set_shallow_size(&mut self, row: usize, size: u64) {
        self.shallow_sizes[row] = size;
    }

    /// Add references after those the object has.
    pub(crate) fn extend_references(
        &mut self,
        row: usize,
        targets: impl IntoIterator<Item = ObjectId>,
    ) {
        let start = self.reference_starts[row] as usize;
        let end = start + self.reference_counts[row] as usize;
        // Only the last span of the array can grow in place.
        if end != self.references.len() {
            self.reference_starts[row] = self.references.len() as u64;
            self.references.extend_from_within(start..end);
        }
        self.references.extend(targets);
        self.reference_counts[row] =
            count(self.references.len() - self.reference_starts[row] as usize);
        self.open.0 = self.references.len();
    }

    /// Add or replace one object, keeping the address order.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn insert(&mut self, id: ObjectId, object: super::HeapObject) {
        assert_eq!(id, object.id, "an object is stored at its own address");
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
