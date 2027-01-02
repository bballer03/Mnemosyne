//! Collections and arrays by how many elements they hold and by how full they
//! are: `collections_grouped_by_size`, `arrays_grouped_by_size`,
//! `collection_fill_ratio` and `array_fill_ratio`. Maps by how badly their keys
//! collide: `map_collision_ratio`. The table of the collection classes that can
//! be read is here too.
//! See docs/parity/specs/P4-06-known-collections.md and
//! docs/parity/specs/P4-07-10-collection-distributions.md and
//! docs/parity/specs/P4-11-12-maps.md.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::graph::DominatorTree;
use crate::hprof::{ClassId, FieldValue, ObjectKind};
use crate::operation::{walk, OperationPhase};
use crate::snapshot::Snapshot;

use super::overview::subclasses;
use super::registry::{Row, RowOf, Section};
use super::{CellValue, ObjectSet};

pub(crate) mod entries;
pub(crate) mod values;

/// How the size and the backing array of a collection class are read. A path
/// names a field, or a field of the object a field holds.
#[derive(Debug, Clone, Copy)]
enum Layout {
    /// Holds nothing, ever.
    Empty,
    /// A size field, and the backing array if the class has one.
    Sized(&'static str, Option<&'static str>),
    /// A size field, and an array of keys and values in turn.
    Pairs(&'static str, &'static str),
    /// The size is the length of the backing array.
    Length(&'static str),
    /// The size is how many elements of the backing array are set.
    Used(&'static str),
    /// A ring of elements from `head` to `tail`.
    Deque,
    /// One or two elements in fields: `e0`, and `e1` unless it is the marker
    /// for none.
    Fields(u64),
    /// One element in a field.
    Single(&'static str),
    /// `n` times one element.
    Copies,
    /// Nodes linked by `next`, counted from the field named.
    Chain(&'static str),
    /// A skip list map, whose first node holds no entry.
    SkipList,
    /// A `size` field, or else nodes linked by `next`.
    Linked,
    /// A tree: a size, and no capacity.
    Tree(&'static str),
    /// `Properties`, which keeps its entries in `map` since Java 9.
    Properties,
    /// `ConcurrentHashMap`, new or old.
    Concurrent,
    /// A bit for each constant of the enum that is in the set.
    Bits,
    /// Reads all it says through the collection in this field.
    View(&'static str),
    /// A collection whose layout is not known.
    Unknown,
}

/// The sets and maps that have no slot two keys could share: no table, or one
/// that MAT does not look at.
fn never_collides(class: &str) -> bool {
    matches!(
        class.strip_prefix("java.util."),
        Some(
            "Collections$EmptySet"
                | "Collections$EmptyMap"
                | "Collections$SingletonSet"
                | "Collections$SingletonMap"
                | "ImmutableCollections$Set0"
                | "ImmutableCollections$Set1"
                | "ImmutableCollections$Set12"
                | "ImmutableCollections$Set2"
                | "ImmutableCollections$SetN"
        )
    )
}

/// The views that are neither a map nor a set: the values of a map, and a
/// wrapper of a collection. A wrapper of a set extends the latter.
fn neither_map_nor_set(class: &str) -> bool {
    class == "java.lang.ProcessEnvironment$StringValues"
        || (class.starts_with("java.util.")
            && ["Values", "ValueCollection", "ValuesView"]
                .iter()
                .any(|end| class.ends_with(end)))
        || matches!(
            class,
            "java.util.Collections$UnmodifiableCollection"
                | "java.util.Collections$SynchronizedCollection"
                | "java.util.Collections$CheckedCollection"
        )
}

const HASH_MAP: Layout = Layout::Sized("size", Some("table"));
const OUTER: Layout = Layout::View("this$0");

/// The classes read, by name. A class not named here is read as the nearest of
/// its superclasses that is.
fn layout(class: &str) -> Option<Layout> {
    use Layout::*;
    let Some(name) = class.strip_prefix("java.util.") else {
        return match class {
            "java.lang.ThreadLocal$ThreadLocalMap" => Some(HASH_MAP),
            "java.lang.ProcessEnvironment$StringEnvironment" => Some(View("m")),
            "java.lang.ProcessEnvironment$StringValues" => Some(View("c")),
            "java.lang.ProcessEnvironment$StringKeySet"
            | "java.lang.ProcessEnvironment$StringEntrySet" => Some(View("s")),
            "sun.awt.WeakIdentityHashMap" => Some(Sized("map.size", Some("map.table"))),
            "javax.script.SimpleBindings" => Some(View("map")),
            "javax.management.openmbean.TabularDataSupport" => Some(View("dataMap")),
            "java.awt.RenderingHints" => Some(View("hintmap")),
            "java.beans.beancontext.BeanContextSupport" => Some(View("children")),
            "sun.util.resources.ParallelListResourceBundle" => Some(View("lookup")),
            _ => None,
        };
    };
    Some(match name {
        "Collections$EmptyList"
        | "Collections$EmptySet"
        | "Collections$EmptyMap"
        | "ImmutableCollections$Set0"
        | "ImmutableCollections$List0"
        | "concurrent.SynchronousQueue" => Empty,
        "ArrayList" => Sized("size", Some("elementData")),
        "Vector" => Sized("elementCount", Some("elementData")),
        "PriorityQueue" | "concurrent.PriorityBlockingQueue" => Sized("size", Some("queue")),
        "concurrent.DelayQueue" => Sized("q.size", Some("q.queue")),
        "Arrays$ArrayList" => Length("a"),
        "ArrayList$SubList" => Sized("size", Some("root.elementData")),
        "concurrent.ArrayBlockingQueue" => Sized("count", Some("items")),
        "ArrayDeque" => Deque,
        "concurrent.CopyOnWriteArrayList" => Used("array"),
        "concurrent.CopyOnWriteArraySet" => Used("al.array"),
        "ImmutableCollections$ListN" => Length("elements"),
        // Its table has twice the slots of its elements.
        "ImmutableCollections$SetN" => Sized("size", Some("elements")),
        "ImmutableCollections$List1" | "ImmutableCollections$Set1" => Fields(1),
        "ImmutableCollections$List12"
        | "ImmutableCollections$Set12"
        // Java 9's names.
        | "ImmutableCollections$List2"
        | "ImmutableCollections$Set2" => Fields(2),
        "Collections$SingletonList" | "Collections$SingletonSet" => Single("element"),
        "Collections$SingletonMap" => Single("k"),
        "Collections$CopiesList" => Copies,
        "LinkedList" => Linked,
        "concurrent.LinkedBlockingQueue"
        | "concurrent.LinkedTransferQueue"
        | "concurrent.ConcurrentLinkedQueue"
        | "concurrent.ConcurrentLinkedDeque" => Chain("head"),
        "concurrent.LinkedBlockingDeque" => Chain("first"),
        "IdentityHashMap" | "ImmutableCollections$MapN" => Pairs("size", "table"),
        "Properties" => Properties,
        "HashMap" | "WeakHashMap" => HASH_MAP,
        "Hashtable" => Sized("count", Some("table")),
        "concurrent.ConcurrentHashMap" => Concurrent,
        "concurrent.ConcurrentHashMap$Segment" => Sized("count", Some("table")),
        "HashSet" => Sized("map.size", Some("map.table")),
        "jar.Attributes" => Sized("map.size", Some("map.table")),
        "TreeMap" => Tree("size"),
        "TreeSet" => Tree("m.size"),
        "concurrent.ConcurrentSkipListMap" => SkipList,
        "EnumMap" => Sized("size", Some("vals")),
        "RegularEnumSet" => Bits,
        "HashMap$KeySet"
        | "HashMap$Values"
        | "HashMap$EntrySet"
        | "LinkedHashMap$LinkedKeySet"
        | "LinkedHashMap$LinkedValues"
        | "LinkedHashMap$LinkedEntrySet"
        | "Hashtable$KeySet"
        | "Hashtable$ValueCollection"
        | "Hashtable$EntrySet"
        | "WeakHashMap$KeySet"
        | "WeakHashMap$Values"
        | "WeakHashMap$EntrySet"
        | "IdentityHashMap$KeySet"
        | "IdentityHashMap$Values"
        | "IdentityHashMap$EntrySet"
        | "EnumMap$KeySet"
        | "EnumMap$Values"
        | "EnumMap$EntrySet"
        | "TreeMap$Values"
        | "TreeMap$EntrySet" => OUTER,
        "TreeMap$KeySet"
        | "concurrent.ConcurrentSkipListMap$KeySet"
        | "concurrent.ConcurrentSkipListMap$Values"
        | "concurrent.ConcurrentSkipListMap$EntrySet"
        | "concurrent.ConcurrentSkipListSet" => View("m"),
        "concurrent.ConcurrentHashMap$KeySetView"
        | "concurrent.ConcurrentHashMap$ValuesView"
        | "concurrent.ConcurrentHashMap$EntrySetView" => View("map"),
        "Collections$UnmodifiableCollection"
        | "Collections$SynchronizedCollection"
        | "Collections$CheckedCollection" => View("c"),
        "Collections$UnmodifiableMap"
        | "Collections$SynchronizedMap"
        | "Collections$CheckedMap"
        | "Collections$SetFromMap" => View("m"),
        "Collections$CheckedMap$CheckedEntrySet" => View("s"),
        "Properties$EntrySet" => View("entrySet"),
        "AbstractList" | "AbstractSet" | "AbstractMap" | "AbstractCollection" => Unknown,
        _ => return None,
    })
}

/// What a collection says of itself.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Reading {
    size: u64,
    /// For a collection with a capacity: what fills it, and the capacity.
    fill: Option<(u64, u64)>,
}

impl Reading {
    fn backed(size: u64, capacity: u64) -> Self {
        Self {
            size,
            fill: Some((size, capacity)),
        }
    }

    fn unbacked(size: u64) -> Self {
        Self { size, fill: None }
    }
}

/// A class of the user's, read by the fields they name.
pub(super) struct Custom<'a> {
    pub class: &'a str,
    pub size: &'a str,
    pub array: Option<&'a str>,
    /// The fields of an entry, for `hash_entries`.
    pub entry: Option<entries::Names<'a>>,
}

struct Reader<'a, S> {
    snapshot: &'a S,
    /// The layout of each class met; `None` if its objects are no collections.
    layouts: HashMap<ClassId, Option<Layout>>,
    custom: Option<(HashSet<ClassId>, Custom<'a>)>,
}

/// Views can be views of views; a damaged dump can make one of itself.
const VIEWS: usize = 8;

impl<S: Snapshot> Reader<'_, S> {
    /// The value at `path` from `number`.
    fn value(&self, number: u32, path: &str) -> Option<FieldValue> {
        let mut number = number;
        let mut names = path.split('.').peekable();
        loop {
            let id = self.snapshot.object_ids().0[number as usize];
            let value = self
                .snapshot
                .field(self.snapshot.object(id)?, names.next()?)?;
            if names.peek().is_none() {
                return Some(value);
            }
            number = self.referred(value)??;
        }
    }

    /// The object a field value names: `Some(None)` for null, `None` if the
    /// value is no reference or the dump has no such object.
    fn referred(&self, value: FieldValue) -> Option<Option<u32>> {
        match value {
            FieldValue::ObjectRef(None) => Some(None),
            FieldValue::ObjectRef(Some(id)) => self.snapshot.number_of(id).map(Some),
            _ => None,
        }
    }

    fn reference(&self, number: u32, path: &str) -> Option<Option<u32>> {
        self.referred(self.value(number, path)?)
    }

    /// A count in a field: a whole number that is not negative.
    fn count(&self, number: u32, path: &str) -> Option<u64> {
        match self.value(number, path)? {
            FieldValue::Int(value) => u64::try_from(value).ok(),
            FieldValue::Long(value) => u64::try_from(value).ok(),
            _ => None,
        }
    }

    /// The length of the object array at `path`; 0 for null.
    fn length(&self, number: u32, path: &str) -> Option<u64> {
        match self.reference(number, path)? {
            None => Some(0),
            Some(array) => self.array_length(array),
        }
    }

    fn array_length(&self, number: u32) -> Option<u64> {
        let id = self.snapshot.object_ids().0[number as usize];
        match self.snapshot.object(id)?.kind {
            ObjectKind::ObjectArray { length } => Some(u64::from(length)),
            _ => None,
        }
    }

    /// The slots that are not null. As MAT counts: a slot naming an object
    /// the dump does not hold counts, unless no slot names one it holds.
    fn set_elements(&self, number: u32) -> u64 {
        let (mut set, mut held) = (0, false);
        for id in self.snapshot.elements(number).flatten() {
            set += 1;
            held = held || self.snapshot.number_of(id).is_some();
        }
        if held {
            set
        } else {
            0
        }
    }

    /// Whether the array's slots name objects, none of which the dump holds.
    fn names_nothing_held(&self, array: u32) -> bool {
        self.set_elements(array) == 0 && self.snapshot.elements(array).flatten().next().is_some()
    }

    /// The nodes from `first`, by `next`, that hold an item or a value.
    fn chain(&self, first: Option<u32>) -> Option<u64> {
        let (mut next, mut found) = (first, 0);
        let mut seen = HashSet::new();
        while let Some(node) = next {
            if !seen.insert(node) {
                break;
            }
            let held = self
                .reference(node, "item")
                .or_else(|| self.reference(node, "val"))
                .or_else(|| self.reference(node, "value"));
            // The head of a queue or a map is a node that holds nothing.
            found += u64::from(held?.is_some());
            next = self.reference(node, "next")?;
        }
        Some(found)
    }

    fn has(&self, number: u32, field: &str) -> bool {
        self.value(number, field).is_some()
    }

    /// The layout of the class of `number`: that of the nearest class named.
    fn layout_of(&mut self, number: u32) -> Option<Layout> {
        let class = self.snapshot.class_of(number);
        let snapshot = self.snapshot;
        *self.layouts.entry(class).or_insert_with(|| {
            let mut next = snapshot.class(class);
            // A damaged dump can name a class as its own ancestor.
            for _ in 0..1000 {
                let at = next?;
                if let Some(found) = at.name.as_deref().and_then(layout) {
                    return Some(found);
                }
                next = snapshot.class(at.super_class_id);
            }
            None
        })
    }

    /// The name of the class that gave `number` its layout, or of a wrapper
    /// of a set on the way to it.
    fn known_as(&self, number: u32) -> Option<&str> {
        let mut next = self.snapshot.class(self.snapshot.class_of(number));
        for _ in 0..1000 {
            let at = next?;
            if let Some(name) = at.name.as_deref() {
                let set_wrapper =
                    name.starts_with("java.util.Collections$") && name.ends_with("Set");
                if set_wrapper || layout(name).is_some() {
                    return Some(name);
                }
            }
            next = self.snapshot.class(at.super_class_id);
        }
        None
    }

    /// `None` if the object is no collection, `Some(None)` if it is one that
    /// cannot be read.
    fn read(&mut self, number: u32) -> Option<Option<Reading>> {
        if self.array_length(number).is_some() {
            let used = self.set_elements(number);
            return Some(Some(Reading::backed(used, self.array_length(number)?)));
        }
        if let Some((classes, custom)) = &self.custom {
            if classes.contains(&self.snapshot.class_of(number)) {
                let size = self.count(number, custom.size);
                return Some(match custom.array {
                    None => size.map(Reading::unbacked),
                    // Without an array there is no capacity to fill.
                    Some(array) => size.and_then(|size| {
                        Some(match self.reference(number, array)? {
                            None => Reading::unbacked(size),
                            Some(array) => Reading::backed(size, self.array_length(array)?),
                        })
                    }),
                });
            }
        }
        let layout = self.layout_of(number)?;
        Some(self.read_as(number, layout, 0))
    }

    fn read_as(&mut self, number: u32, layout: Layout, views: usize) -> Option<Reading> {
        Some(match layout {
            Layout::Empty => Reading::unbacked(0),
            Layout::Sized(size, None) => Reading::unbacked(self.count(number, size)?),
            Layout::Sized(size, Some(array)) => {
                let size = self.count(number, size)?;
                // As MAT: a hash table not made yet holds nothing and is
                // counted so; a list without its array has no capacity.
                match self.reference(number, array)? {
                    None if !array.ends_with("table") => Reading::unbacked(size),
                    None => Reading::backed(size, 0),
                    Some(array) => Reading::backed(size, self.array_length(array)?),
                }
            }
            Layout::Pairs(size, array) => {
                Reading::backed(self.count(number, size)?, self.length(number, array)? / 2)
            }
            Layout::Length(array) => {
                let length = self.length(number, array)?;
                let size = match self.reference(number, array)? {
                    // As for `set_elements`: a list of nothing the dump holds.
                    Some(array) if self.names_nothing_held(array) => 0,
                    _ => length,
                };
                Reading::backed(size, length)
            }
            Layout::Used(array) => {
                let used = match self.reference(number, array)? {
                    None => 0,
                    Some(array) => self.set_elements(array),
                };
                Reading::backed(used, self.length(number, array)?)
            }
            Layout::Deque => {
                let capacity = self.length(number, "elements")?;
                let head = i64::try_from(self.count(number, "head")?).ok()?;
                let tail = i64::try_from(self.count(number, "tail")?).ok()?;
                let mut size = tail - head;
                if size < 0 {
                    size += capacity as i64;
                }
                Reading::backed(u64::try_from(size).ok()?, capacity)
            }
            Layout::Fields(capacity) => {
                let first = self.reference(number, "e0")?;
                let (size, set) = if capacity == 1 {
                    (1, u64::from(first.is_some()))
                } else {
                    let second = self.reference(number, "e1")?;
                    // Java 9 has no marker, and always two.
                    let none = self.no_element(number);
                    (
                        1 + u64::from(second.is_some() && second != none),
                        u64::from(first.is_some()) + u64::from(second.is_some()),
                    )
                };
                Reading {
                    size,
                    fill: Some((set, capacity)),
                }
            }
            Layout::Single(element) => Reading {
                size: 1,
                fill: Some((u64::from(self.reference(number, element)?.is_some()), 1)),
            },
            Layout::Copies => {
                let copies = self.count(number, "n")?;
                Reading::backed(copies, copies)
            }
            Layout::Chain(first) => {
                let first = self.reference(number, first)?;
                Reading::unbacked(self.chain(first)?)
            }
            Layout::SkipList => {
                // The head is made when first needed.
                let first = match self.reference(number, "head")? {
                    None => None,
                    Some(head) => self.reference(self.reference(head, "node")??, "next")?,
                };
                Reading::unbacked(self.chain(first)?)
            }
            Layout::Linked => match self.count(number, "size") {
                Some(size) => Reading::unbacked(size),
                None => {
                    let first = self.reference(number, "first")?;
                    Reading::unbacked(self.chain(first)?)
                }
            },
            Layout::Tree(size) => Reading::unbacked(self.count(number, size)?),
            Layout::Properties => {
                let held = matches!(self.reference(number, "map"), Some(Some(_)));
                let layout = if held {
                    Layout::Sized("map.baseCount", Some("map.table"))
                } else {
                    Layout::Sized("count", Some("table"))
                };
                return self.read_as(number, layout, views);
            }
            Layout::Concurrent => {
                if self.has(number, "segments") {
                    return self.segments(number);
                }
                let layout = Layout::Sized("baseCount", Some("table"));
                return self.read_as(number, layout, views);
            }
            Layout::Bits => {
                let FieldValue::Long(bits) = self.value(number, "elements")? else {
                    return None;
                };
                Reading::backed(
                    u64::from(bits.count_ones()),
                    self.length(number, "universe")?,
                )
            }
            Layout::View(field) => {
                let under = self.reference(number, field)??;
                let layout = self.layout_of(under)?;
                if views == VIEWS {
                    return None;
                }
                return self.read_as(under, layout, views + 1);
            }
            Layout::Unknown => return None,
        })
    }

    /// The share of a map's entries that are not the first in their slot.
    /// `None` if the object is no map, `Some(None)` if it cannot be read.
    fn collision(&mut self, number: u32) -> Option<Option<f64>> {
        if self.array_length(number).is_some() {
            return None;
        }
        if let Some((classes, custom)) = &self.custom {
            if classes.contains(&self.snapshot.class_of(number)) {
                let (size, array) = (custom.size, custom.array?);
                return Some(self.hashed(number, size, array));
            }
        }
        let layout = self.layout_of(number)?;
        self.collision_as(number, layout, 0)
    }

    fn collision_as(&mut self, number: u32, layout: Layout, views: usize) -> Option<Option<f64>> {
        let name = self.known_as(number)?;
        if never_collides(name) {
            return Some(Some(0.0));
        }
        if neither_map_nor_set(name) {
            return None;
        }
        match layout {
            Layout::Sized(size, Some(array)) if array.ends_with("table") => {
                Some(self.hashed(number, size, array))
            }
            Layout::Pairs(_, array) => Some(self.probed(number, array)),
            Layout::Properties => {
                let held = matches!(self.reference(number, "map"), Some(Some(_)));
                Some(if held {
                    self.hashed(number, "map.baseCount", "map.table")
                } else {
                    self.hashed(number, "count", "table")
                })
            }
            Layout::Concurrent if self.has(number, "segments") => {
                Some(self.segment_collisions(number))
            }
            Layout::Concurrent => Some(self.hashed(number, "baseCount", "table")),
            // Trees and enum maps have no slot two keys could share.
            Layout::Tree(_) | Layout::SkipList | Layout::Bits => Some(Some(0.0)),
            Layout::Sized("size", Some("vals")) => Some(Some(0.0)),
            Layout::View(field) => {
                let under = self.reference(number, field)??;
                let layout = self.layout_of(under)?;
                if views == VIEWS {
                    return Some(None);
                }
                self.collision_as(under, layout, views + 1)
            }
            _ => None,
        }
    }

    /// The slots of the table at `path` that are set; 0 for no table.
    fn used(&self, number: u32, path: &str) -> Option<u64> {
        match self.reference(number, path)? {
            None => Some(0),
            Some(array) => {
                self.array_length(array)?;
                Some(self.set_elements(array))
            }
        }
    }

    fn hashed(&self, number: u32, size: &str, table: &str) -> Option<f64> {
        let size = self.count(number, size)?;
        Some(crowded(size, self.used(number, table)?))
    }

    /// The old `ConcurrentHashMap`, whose segments each have a table.
    fn segment_collisions(&self, number: u32) -> Option<f64> {
        let segments = self.reference(number, "segments")??;
        self.array_length(segments)?;
        let (mut size, mut used) = (0, 0);
        for id in self.snapshot.elements(segments).flatten() {
            let segment = self.snapshot.number_of(id)?;
            size += self.count(segment, "count")?;
            used += self.used(segment, "table")?;
        }
        Some(crowded(size, used))
    }

    /// A table of keys and values in turn, where a key whose slot is taken goes
    /// to the next free pair: how often one pair in use follows another, the
    /// first following the last. The weights are MAT's.
    fn probed(&self, number: u32, path: &str) -> Option<f64> {
        let Some(array) = self.reference(number, path)? else {
            return Some(0.0);
        };
        self.array_length(array)?;
        let slots: Vec<bool> = self
            .snapshot
            .elements(array)
            .map(|id| id.is_some())
            .collect();
        let taken: Vec<bool> = slots.chunks_exact(2).map(|pair| pair[0]).collect();
        let (mut held, mut following) = (0u32, 0u32);
        for at in 0..taken.len() {
            if taken[at] {
                held += 1;
                following += u32::from(taken[(at + taken.len() - 1) % taken.len()]);
            }
        }
        if held == 0 {
            return Some(0.0);
        }
        let share = f64::from(following) / f64::from(held);
        Some(0.29 * share + 0.21 * share * share)
    }

    /// `ImmutableCollections.EMPTY`, which stands for no second element.
    fn no_element(&self, number: u32) -> Option<u32> {
        let mut next = self.snapshot.class(self.snapshot.class_of(number));
        for _ in 0..1000 {
            let at = next?;
            if at.name.as_deref() == Some("java.util.ImmutableCollections$List12")
                || at.name.as_deref() == Some("java.util.ImmutableCollections$Set12")
            {
                break;
            }
            next = self.snapshot.class(at.super_class_id);
        }
        let outer = self
            .snapshot
            .classes()
            .find(|class| class.name.as_deref() == Some("java.util.ImmutableCollections"))?;
        let statics = self.snapshot.statics(outer.class_obj_id);
        let (_, value) = statics.iter().find(|(name, _)| name == "EMPTY")?;
        self.referred(value.clone())?
    }

    /// The old `ConcurrentHashMap`: its segments' counts and capacities added.
    fn segments(&mut self, number: u32) -> Option<Reading> {
        let segments = self.reference(number, "segments")??;
        self.array_length(segments)?;
        let segments: Vec<u32> = self
            .snapshot
            .elements(segments)
            .flatten()
            .map(|id| self.snapshot.number_of(id))
            .collect::<Option<_>>()?;
        let (mut size, mut capacity) = (0, 0);
        for segment in segments {
            size += self.count(segment, "count")?;
            capacity += self.length(segment, "table")?;
        }
        // As MAT: the map counts as full. Its segments are collections of
        // their own, and they say what their tables waste.
        Some(Reading {
            size,
            fill: Some((capacity, capacity)),
        })
    }
}

/// Of `size` entries in `used` slots, the share that are not alone or first.
fn crowded(size: u64, used: u64) -> f64 {
    if size == 0 {
        0.0
    } else {
        (size as f64 - used as f64) / size as f64
    }
}

/// The objects asked about, read. Returns how many are collections that could
/// not be read.
fn read_all<S: Snapshot>(
    snapshot: &S,
    set: Option<&ObjectSet>,
    custom: Option<Custom<'_>>,
    each: impl FnMut(u32, Reading),
) -> Result<usize, String> {
    walk_all(snapshot, set, custom, Reader::read, each)
}

/// What `read` says of the objects asked about, as `read_all`.
fn walk_all<'a, S: Snapshot, T>(
    snapshot: &'a S,
    set: Option<&ObjectSet>,
    custom: Option<Custom<'a>>,
    mut read: impl FnMut(&mut Reader<'a, S>, u32) -> Option<Option<T>>,
    mut each: impl FnMut(u32, T),
) -> Result<usize, String> {
    // A collection says its size and array in fields.
    if !snapshot.values_available() {
        return Err("collections are not available: the dump's values are not kept".to_string());
    }
    let custom = custom.map(|custom| (subclasses(snapshot, custom.class), custom));
    if let Some((classes, custom)) = &custom {
        if classes.is_empty() {
            return Err(format!("no class named '{}'", custom.class));
        }
    }
    let mut reader = Reader {
        snapshot,
        layouts: HashMap::new(),
        custom,
    };
    let all = snapshot.object_ids().0.len() as u32;
    let count = set.map_or(all, |set| set.numbers().len() as u32);
    let mut unread = 0;
    for at in walk(OperationPhase::Analyzing, "objects", 0..count) {
        let number = set.map_or(at, |set| set.numbers()[at as usize]);
        match read(&mut reader, number) {
            Some(Some(reading)) => each(number, reading),
            Some(None) => unread += 1,
            None => {}
        }
    }
    Ok(unread)
}

/// What to say of the collections no row counts.
fn left_out(unread: usize) -> Option<String> {
    (unread > 0).then(|| format!("{unread} collections are left out: they cannot be read."))
}

/// A group of collections that are one row.
#[derive(Default)]
struct Group {
    numbers: Vec<u32>,
    shallow: u64,
    wasted: i64,
}

impl Group {
    fn add(&mut self, snapshot: &impl Snapshot, number: u32) {
        self.numbers.push(number);
        self.shallow += snapshot.shallow_size(number);
    }
}

/// What each group retains at least, found in one walk.
fn retained(snapshot: &impl Snapshot, dominator: &DominatorTree, groups: &[&Group]) -> Vec<u64> {
    const NONE: u32 = u32::MAX;
    let mut group_of = vec![NONE; snapshot.object_ids().0.len()];
    for (at, group) in groups.iter().enumerate() {
        for &number in &group.numbers {
            group_of[number as usize] = at as u32;
        }
    }
    dominator.min_retained_sizes(groups.len(), |number| {
        let at = group_of[number as usize];
        [(at != NONE).then_some(at as usize), None]
    })
}

/// A row that stands for its group's objects.
fn row(cells: Vec<CellValue>, what: String, numbers: Vec<u32>) -> Row {
    let section = Section {
        what,
        set: ObjectSet::new(numbers),
        rows: Vec::new(),
    };
    Row::new(cells, RowOf::Section(Arc::new(section)))
}

fn int(value: u64) -> CellValue {
    CellValue::Int(value as i64)
}

/// The collections grouped by their size, largest shallow size first.
pub(super) fn grouped_by_size(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: Option<&ObjectSet>,
    custom: Option<Custom<'_>>,
) -> Result<(Vec<Row>, Option<String>), String> {
    let mut groups: BTreeMap<u64, Group> = BTreeMap::new();
    let unread = read_all(snapshot, set, custom, |number, reading| {
        groups
            .entry(reading.size)
            .or_default()
            .add(snapshot, number);
    })?;
    let mut groups: Vec<(u64, Group)> = groups.into_iter().collect();
    // Stable, so groups of one shallow size stay by length.
    groups.sort_by_key(|(_, group)| Reverse(group.shallow));
    let all: Vec<&Group> = groups.iter().map(|(_, group)| group).collect();
    let sizes = retained(snapshot, dominator, &all);
    let rows = groups
        .into_iter()
        .zip(sizes)
        .map(|((length, group), retained)| {
            let cells = vec![
                int(length),
                int(group.numbers.len() as u64),
                int(group.shallow),
                int(retained),
            ];
            row(
                cells,
                format!("collections of size {length}"),
                group.numbers,
            )
        })
        .collect();
    Ok((rows, left_out(unread)))
}

/// The arrays grouped by their length and the size of one, primitive arrays
/// too, largest shallow size first.
pub(super) fn arrays_by_size(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: Option<&ObjectSet>,
) -> Vec<Row> {
    let mut groups: BTreeMap<(u64, u64), Group> = BTreeMap::new();
    let ids = &snapshot.object_ids().0;
    let count = set.map_or(ids.len() as u32, |set| set.numbers().len() as u32);
    for at in walk(OperationPhase::Analyzing, "objects", 0..count) {
        let number = set.map_or(at, |set| set.numbers()[at as usize]);
        let Some(object) = snapshot.object(ids[number as usize]) else {
            continue;
        };
        let (ObjectKind::ObjectArray { length } | ObjectKind::PrimitiveArray { length, .. }) =
            object.kind
        else {
            continue;
        };
        groups
            .entry((u64::from(length), snapshot.shallow_size(number)))
            .or_default()
            .add(snapshot, number);
    }
    let mut groups: Vec<((u64, u64), Group)> = groups.into_iter().collect();
    // Stable, so groups of one shallow size stay by length.
    groups.sort_by_key(|(_, group)| Reverse(group.shallow));
    let all: Vec<&Group> = groups.iter().map(|(_, group)| group).collect();
    let sizes = retained(snapshot, dominator, &all);
    groups
        .into_iter()
        .zip(sizes)
        .map(|(((length, instance), group), retained)| {
            let cells = vec![
                int(length),
                int(instance),
                int(group.numbers.len() as u64),
                int(group.shallow),
                int(retained),
            ];
            row(cells, format!("arrays of length {length}"), group.numbers)
        })
        .collect()
}

/// Maps and hash sets by how badly their keys collide, best first.
pub(super) fn collision_ratio(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: Option<&ObjectSet>,
    segments: u32,
    custom: Option<Custom<'_>>,
) -> Result<(Vec<Row>, Option<String>), String> {
    let mut groups: BTreeMap<u64, Group> = BTreeMap::new();
    let unread = walk_all(snapshot, set, custom, Reader::collision, |number, ratio| {
        groups
            .entry(bound(ratio, ARRAY_TOP, segments).to_bits())
            .or_default()
            .add(snapshot, number);
    })?;
    let all: Vec<&Group> = groups.values().collect();
    let sizes = retained(snapshot, dominator, &all);
    let rows = groups
        .into_iter()
        .zip(sizes)
        .map(|((bits, group), retained)| {
            let name = range_name(f64::from_bits(bits), ARRAY_TOP);
            let cells = vec![
                CellValue::Str(name.clone()),
                int(group.numbers.len() as u64),
                int(group.shallow),
                int(retained),
            ];
            let what = format!("maps with a collision ratio {name}");
            row(cells, what, group.numbers)
        })
        .collect();
    Ok((rows, left_out(unread)))
}

/// Where the ranges of fill ratios end. A hash table can hold more entries than
/// it has slots; an array cannot, but a collection asked as one can.
pub(super) const COLLECTION_TOP: f64 = 5.0;
pub(super) const ARRAY_TOP: f64 = 1.0;

/// The upper bound of the range `ratio` is in: the smallest `top - i * step`
/// that is not below it, and 0 for an empty one. The bounds are computed as MAT
/// computes them, since rounding moves ratios at a bound.
fn bound(ratio: f64, top: f64, segments: u32) -> f64 {
    if ratio <= 0.0 {
        return 0.0;
    }
    let step = 1.0 / f64::from(segments);
    if ratio > top {
        return f64::INFINITY;
    }
    let mut bound = top;
    for i in 1.. {
        let next = top - f64::from(i) * step;
        if next < ratio || next <= 0.0 {
            break;
        }
        bound = next;
    }
    bound
}

/// A range by its upper bound, which is not finite for the one above `top`.
fn range_name(bound: f64, top: f64) -> String {
    if bound.is_finite() {
        format!("<= {bound:.2}")
    } else {
        format!("> {top:.2}")
    }
}

/// Collections and object arrays by their fill ratio, emptiest first. The
/// ranges go up to `top`; one more holds what is above it.
pub(super) fn fill_ratio(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: Option<&ObjectSet>,
    top: f64,
    segments: u32,
    custom: Option<Custom<'_>>,
) -> Result<(Vec<Row>, Option<String>), String> {
    let slot = f64::from(snapshot.reference_size());
    // By the bound's bits, which are in the order of the numbers from 0 up.
    let mut groups: BTreeMap<u64, Group> = BTreeMap::new();
    let unread = read_all(snapshot, set, custom, |number, reading| {
        let Some((filled, capacity)) = reading.fill else {
            return;
        };
        let ratio = if capacity == 0 && filled == 0 {
            1.0
        } else {
            filled as f64 / capacity as f64
        };
        let group = groups
            .entry(bound(ratio, top, segments).to_bits())
            .or_default();
        group.add(snapshot, number);
        if capacity > 0 {
            group.wasted += (capacity as f64 * slot * (1.0 - ratio)) as i64;
        }
    })?;
    let all: Vec<&Group> = groups.values().collect();
    let sizes = retained(snapshot, dominator, &all);
    let rows = groups
        .into_iter()
        .zip(sizes)
        .map(|((bits, group), retained)| {
            let name = range_name(f64::from_bits(bits), top);
            let cells = vec![
                CellValue::Str(name.clone()),
                int(group.numbers.len() as u64),
                int(group.shallow),
                CellValue::Int(group.wasted),
                int(retained),
            ];
            let what = format!("objects with a fill ratio {name}");
            row(cells, what, group.numbers)
        })
        .collect();
    Ok((rows, left_out(unread)))
}

#[cfg(test)]
mod tests {
    use super::{bound, layout, Layout};

    #[test]
    fn a_ratio_is_in_the_range_up_to_the_next_bound() {
        assert_eq!(bound(0.0, 5.0, 5), 0.0);
        assert_eq!(format!("{:.2}", bound(0.01, 5.0, 5)), "0.20");
        assert_eq!(format!("{:.2}", bound(1.0, 5.0, 5)), "1.00");
        assert_eq!(format!("{:.2}", bound(1.5, 5.0, 5)), "1.60");
        assert_eq!(bound(7.0, 5.0, 5), f64::INFINITY);
        assert_eq!(bound(f64::INFINITY, 5.0, 5), f64::INFINITY);
    }

    #[test]
    fn only_the_named_classes_have_a_layout() {
        assert!(matches!(
            layout("java.util.HashMap"),
            Some(Layout::Sized(..))
        ));
        assert!(layout("java.util.LinkedHashMap").is_none());
        assert!(layout("com.example.Thing").is_none());
    }
}
