//! `hash_entries`: the key and value of each entry of the maps and hash sets.
//! See docs/parity/specs/P4-11-12-maps.md and P4-06-known-collections.md.

use std::collections::HashSet;

use crate::hprof::{FieldValue, ObjectId, ObjectKind};
use crate::snapshot::Snapshot;

use super::super::names::object_name;
use super::super::registry::{Row, RowOf};
use super::super::{CellValue, ObjectSet};
use super::{left_out, neither_map_nor_set, walk_all, Custom, Layout, Reader, VIEWS};

/// A key and a value, each null if it is no object.
pub(crate) type Entry = (Option<ObjectId>, Option<ObjectId>);

fn object(value: Option<FieldValue>) -> Option<ObjectId> {
    match value {
        Some(FieldValue::ObjectRef(to)) => to,
        _ => None,
    }
}

fn field(snapshot: &impl Snapshot, id: ObjectId, name: &str) -> Option<FieldValue> {
    snapshot.field(snapshot.object(id)?, name)
}

/// The fields of one entry of a chain that hold its key and value.
pub(crate) struct Names<'a> {
    pub key: &'a str,
    pub value: &'a str,
}

/// The entries of the hash table with this number, slot by slot and down each
/// chain. A bin that is a tree has no key: its entries hang from `first`.
/// `names` are the user's fields; without them the JDK's are read.
pub(crate) fn chains(
    snapshot: &impl Snapshot,
    table: u32,
    names: Option<&Names<'_>>,
    mut each: impl FnMut(ObjectId, Entry),
) {
    // A damaged chain may go round.
    let mut seen = HashSet::new();
    for slot in snapshot.elements(table) {
        let mut entry = slot;
        while let Some(id) = entry.filter(|&id| seen.insert(id)) {
            // The object is found once for all the fields read.
            let Some(at) = snapshot.object(id) else {
                break;
            };
            let read = |name| snapshot.field(at, name);
            if let Some(names) = names {
                if let Some(key) = read(names.key) {
                    each(id, (object(Some(key)), object(read(names.value))));
                }
            } else if let Some(key) = read("key") {
                let key = object(Some(key));
                // A `ConcurrentHashMap` calls the value `val` and holds no
                // null, so its nodes without a key are no entries.
                match read("val") {
                    Some(value) if key.is_some() => each(id, (key, object(Some(value)))),
                    Some(_) => {}
                    None => each(id, (key, object(read("value")))),
                }
            } else if let Some(value) = read("value") {
                // A weak or thread local map's entry is a reference to its key.
                if let Some(key) = read("referent") {
                    each(id, (object(Some(key)), object(Some(value))));
                }
            }
            entry = object(read("next")).or_else(|| object(read("first")));
        }
    }
}

impl<S: Snapshot> Reader<'_, S> {
    /// The entries of a map or hash set. `None` if the object is none,
    /// `Some(None)` if it cannot be read.
    fn entries(&mut self, number: u32) -> Option<Option<Vec<Entry>>> {
        if self.array_length(number).is_some() {
            return None;
        }
        if let Some((classes, custom)) = &self.custom {
            if classes.contains(&self.snapshot.class_of(number)) {
                let array = custom.array?;
                let names = custom.entry.as_ref()?;
                return Some(self.table(number, array, Some(names)));
            }
        }
        let layout = self.layout_of(number)?;
        self.entries_as(number, layout, 0)
    }

    pub(super) fn entries_as(
        &mut self,
        number: u32,
        layout: Layout,
        views: usize,
    ) -> Option<Option<Vec<Entry>>> {
        let name = self.known_as(number)?;
        if neither_map_nor_set(name) {
            return None;
        }
        match layout {
            Layout::Sized(_, Some(array)) if array.ends_with("table") => {
                Some(self.table(number, array, None))
            }
            Layout::Pairs(_, array) => Some(self.pairs(number, array)),
            Layout::Properties => {
                let held = matches!(self.reference(number, "map"), Some(Some(_)));
                let array = if held { "map.table" } else { "table" };
                Some(self.table(number, array, None))
            }
            Layout::Concurrent if self.has(number, "segments") => {
                Some(self.segment_entries(number))
            }
            Layout::Concurrent => Some(self.table(number, "table", None)),
            Layout::Tree("size") => Some(self.tree(number)),
            Layout::Tree(_) => self.under(number, "m", views),
            Layout::SkipList => Some(self.skip_list(number)),
            Layout::Sized(_, Some("vals")) => Some(self.enum_map(number)),
            Layout::Bits => Some(self.enum_set(number)),
            // The sets without a map: MAT shows each element as key and value.
            Layout::Sized(_, Some(array @ "elements")) => Some(self.elements_of(number, array)),
            Layout::Fields(_) if name.contains("$Set") => Some(self.small_set(number)),
            Layout::Single("element") if name.ends_with("Set") => {
                let element = self.reference(number, "element");
                Some(element.map(|_| {
                    let element = object(field(self.snapshot, self.id(number), "element"));
                    vec![(element, element)]
                }))
            }
            Layout::Single(key @ "k") => {
                let read = |name| object(field(self.snapshot, self.id(number), name));
                Some(Some(vec![(read(key), read("v"))]))
            }
            Layout::View(field) => self.under(number, field, views),
            _ => None,
        }
    }

    /// The entries of the collection in `field`.
    fn under(&mut self, number: u32, path: &str, views: usize) -> Option<Option<Vec<Entry>>> {
        let under = self.reference(number, path)??;
        let layout = self.layout_of(under)?;
        if views == VIEWS {
            return Some(None);
        }
        self.entries_as(under, layout, views + 1)
    }

    pub(super) fn id(&self, number: u32) -> ObjectId {
        self.snapshot.object_ids().0[number as usize]
    }

    /// The key and value that a map's node holds.
    fn node_entry(&self, node: u32) -> Entry {
        let read = |name| field(self.snapshot, self.id(node), name);
        let value = object(read("val").or_else(|| read("value")));
        (object(read("key")), value)
    }

    fn tree(&self, number: u32) -> Option<Vec<Entry>> {
        let nodes = self.tree_nodes(number)?;
        Some(
            nodes
                .into_iter()
                .map(|node| self.node_entry(node))
                .collect(),
        )
    }

    /// A `TreeMap`'s nodes, in key order.
    fn tree_nodes(&self, number: u32) -> Option<Vec<u32>> {
        let mut next = self.reference(number, "root")?;
        let mut above = Vec::new();
        // A damaged tree may go round.
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        loop {
            while let Some(node) = next.filter(|&node| seen.insert(node)) {
                above.push(node);
                next = self.reference(node, "left")?;
            }
            let Some(node) = above.pop() else {
                return Some(found);
            };
            found.push(node);
            next = self.reference(node, "right")?;
        }
    }

    fn skip_list(&self, number: u32) -> Option<Vec<Entry>> {
        let nodes = self.skip_list_nodes(number)?;
        Some(
            nodes
                .into_iter()
                .map(|node| self.node_entry(node))
                .collect(),
        )
    }

    /// A skip list map's nodes after the first, which holds no entry; a node
    /// without a value is a deleted one or marks one.
    fn skip_list_nodes(&self, number: u32) -> Option<Vec<u32>> {
        let mut found = Vec::new();
        let Some(head) = self.reference(number, "head")? else {
            return Some(found);
        };
        let first = self.reference(head, "node")??;
        let mut next = self.reference(first, "next")?;
        let mut seen = HashSet::new();
        while let Some(node) = next.filter(|&node| seen.insert(node)) {
            let (key, value) = self.node_entry(node);
            if key.is_some() && value.is_some() {
                found.push(node);
            }
            next = self.reference(node, "next")?;
        }
        Some(found)
    }

    /// The elements of the array at `path`, null for none.
    fn array(&self, number: u32, path: &str) -> Option<Vec<Option<ObjectId>>> {
        let array = self.reference(number, path)??;
        self.array_length(array)?;
        Some(self.snapshot.elements(array).collect())
    }

    /// A value for each constant of the enum that is a key.
    fn enum_map(&self, number: u32) -> Option<Vec<Entry>> {
        let keys = self.array(number, "keyUniverse")?;
        let values = self.array(number, "vals")?;
        Some(
            keys.into_iter()
                .zip(values)
                .filter(|(_, value)| value.is_some())
                .collect(),
        )
    }

    fn enum_set(&self, number: u32) -> Option<Vec<Entry>> {
        let FieldValue::Long(bits) = self.value(number, "elements")? else {
            return None;
        };
        let universe = self.array(number, "universe")?;
        Some(
            universe
                .into_iter()
                .enumerate()
                .filter(|(at, _)| *at < 64 && bits & (1 << at) != 0)
                .map(|(_, constant)| (constant, constant))
                .collect(),
        )
    }

    fn elements_of(&self, number: u32, path: &str) -> Option<Vec<Entry>> {
        let elements = self.array(number, path)?.into_iter().flatten();
        Some(elements.map(|id| (Some(id), Some(id))).collect())
    }

    /// One or two elements in fields.
    fn small_set(&self, number: u32) -> Option<Vec<Entry>> {
        let none = self.no_element(number);
        let first = object(field(self.snapshot, self.id(number), "e0"));
        let second = match self.reference(number, "e1") {
            Some(second) if second != none => object(field(self.snapshot, self.id(number), "e1")),
            _ => None,
        };
        Some(
            [first, second]
                .into_iter()
                .flatten()
                .map(|id| (Some(id), Some(id)))
                .collect(),
        )
    }

    fn table(&self, number: u32, path: &str, names: Option<&Names<'_>>) -> Option<Vec<Entry>> {
        let mut found = Vec::new();
        if let Some(table) = self.reference(number, path)? {
            self.array_length(table)?;
            chains(self.snapshot, table, names, |_, entry| found.push(entry));
        }
        Some(found)
    }

    /// The node objects of the map with this layout, as its entry set holds
    /// them. `None` if the map keeps none or cannot be read.
    pub(super) fn nodes(&self, number: u32, layout: Layout) -> Option<Vec<ObjectId>> {
        let tables = match layout {
            Layout::Tree("size") => {
                let nodes = self.tree_nodes(number)?;
                return Some(nodes.into_iter().map(|node| self.id(node)).collect());
            }
            Layout::SkipList => {
                let nodes = self.skip_list_nodes(number)?;
                return Some(nodes.into_iter().map(|node| self.id(node)).collect());
            }
            Layout::Sized(_, Some(array)) if array.ends_with("table") => vec![(number, array)],
            Layout::Properties => {
                let held = matches!(self.reference(number, "map"), Some(Some(_)));
                vec![(number, if held { "map.table" } else { "table" })]
            }
            Layout::Concurrent if self.has(number, "segments") => {
                let segments = self.reference(number, "segments")??;
                self.array_length(segments)?;
                let ids = self.snapshot.elements(segments).flatten();
                ids.map(|id| Some((self.snapshot.number_of(id)?, "table")))
                    .collect::<Option<_>>()?
            }
            Layout::Concurrent => vec![(number, "table")],
            _ => return None,
        };
        let mut found = Vec::new();
        for (at, path) in tables {
            if let Some(table) = self.reference(at, path)? {
                self.array_length(table)?;
                chains(self.snapshot, table, None, |node, _| found.push(node));
            }
        }
        Some(found)
    }

    /// A table of keys and values in turn.
    fn pairs(&self, number: u32, path: &str) -> Option<Vec<Entry>> {
        let Some(array) = self.reference(number, path)? else {
            return Some(Vec::new());
        };
        self.array_length(array)?;
        let slots: Vec<Option<ObjectId>> = self.snapshot.elements(array).collect();
        Some(
            slots
                .chunks_exact(2)
                .filter(|pair| pair[0].is_some())
                .map(|pair| (pair[0], pair[1]))
                .collect(),
        )
    }

    /// The old `ConcurrentHashMap`: the tables of its segments in turn.
    fn segment_entries(&self, number: u32) -> Option<Vec<Entry>> {
        let segments = self.reference(number, "segments")??;
        self.array_length(segments)?;
        let mut found = Vec::new();
        for id in self.snapshot.elements(segments).flatten() {
            found.extend(self.table(self.snapshot.number_of(id)?, "table", None)?);
        }
        Some(found)
    }
}

/// `class @ address`, an array with its length.
pub(super) fn labelled(snapshot: &impl Snapshot, number: u32) -> String {
    let id = snapshot.object_ids().0[number as usize];
    let name = match snapshot.class(id) {
        Some(class) => format!("class {}", class.name.as_deref().unwrap_or("<unknown>")),
        None => {
            let name = snapshot.class_name(snapshot.class_of(number));
            let name = name.unwrap_or("<unknown>");
            match snapshot.object(id).map(|object| object.kind) {
                Some(
                    ObjectKind::ObjectArray { length } | ObjectKind::PrimitiveArray { length, .. },
                ) => name.replacen("[]", &format!("[{length}]"), 1),
                _ => name.to_string(),
            }
        }
    };
    format!("{name} @ 0x{id:08X}")
}

/// The name of the object, or else what it is called.
fn shown(snapshot: &impl Snapshot, id: Option<ObjectId>) -> CellValue {
    let Some((id, number)) = id.and_then(|id| Some((id, snapshot.number_of(id)?))) else {
        return CellValue::Null;
    };
    CellValue::Str(object_name(snapshot, id).unwrap_or_else(|| labelled(snapshot, number)))
}

/// One row per entry: maps in object order, entries in table order. A row
/// stands for the value, or for the key if there is none.
pub(crate) fn hash_entries<'a, S: Snapshot>(
    snapshot: &'a S,
    set: Option<&ObjectSet>,
    custom: Option<Custom<'a>>,
) -> Result<(Vec<Row>, Option<String>), String> {
    let mut rows = Vec::new();
    let unread = walk_all(snapshot, set, custom, Reader::entries, |number, entries| {
        if entries.is_empty() {
            return;
        }
        let map = labelled(snapshot, number);
        rows.extend(entries.into_iter().map(|(key, value)| {
            let cells = vec![
                CellValue::Str(map.clone()),
                shown(snapshot, key),
                shown(snapshot, value),
            ];
            let subject = value.or(key).and_then(|id| snapshot.number_of(id));
            Row::new(cells, RowOf::Value(subject))
        }));
    })?;
    Ok((rows, left_out(unread)))
}
