//! Component report: what a set of objects keeps, and whether it wastes it.
//! See docs/parity/specs/P3-05-06-component-report.md.

use std::cmp::Reverse;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::consumers::{self, Consumers};
use super::leaks::Heap;
use super::overview::NOT_AVAILABLE;
use super::reference_leak;
use super::registry::{column, loader_name, Column, ColumnKind, ObjectSet, Row, RowOf, Section};
use super::CellValue;
use crate::analysis::string_analysis::{char_array_text, extract_string_value};
use crate::graph::{retained_by_number, retained_set, DominatorTree};
use crate::hprof::tags::SUB_ROOT_FINALIZING;
use crate::hprof::{field_types, ClassId, GcRootType, ObjectKind};
use crate::operation::{stop_asked, walk, OperationPhase};
use crate::snapshot::Snapshot;

pub(super) const COLUMNS: &[Column] = &[
    column("name", ColumnKind::Text, false),
    column("address", ColumnKind::Address, false),
    column("objects", ColumnKind::Count, false),
    column("shallow_size", ColumnKind::Bytes, false),
    column("retained_size", ColumnKind::Bytes, false),
    column("retained_share", ColumnKind::Share, false),
    column("finding", ColumnKind::Text, false),
];

/// A value is listed if this many arrays hold it.
const DUPLICATES: usize = 10;
/// The characters shown of a duplicate value.
const SHOWN_TEXT: usize = 80;
/// The paths tried from a referent, fewer than `reference_leak` tries.
const MAX_PATHS: usize = 10;

/// The sections that need the collection queries (ledger row P3-500).
const NOT_YET: [&str; 6] = [
    "empty collections",
    "collection fill ratios",
    "zero-length arrays",
    "array fill ratios",
    "primitive arrays with a constant value",
    "map collision ratios",
];

/// What an object's class means for the text it holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextClass {
    Chars,
    Bytes,
    String,
    Other,
}

/// The cells of a row, those not set being empty.
#[derive(Default)]
struct Cells {
    name: String,
    address: Option<u64>,
    objects: Option<u64>,
    shallow: Option<u64>,
    retained: Option<u64>,
    share: Option<(u64, u64)>,
    finding: Option<String>,
}

impl Cells {
    fn row(self, of: RowOf) -> Row {
        let int = |value: Option<u64>| value.map_or(CellValue::Null, |v| CellValue::Int(v as i64));
        Row {
            cells: vec![
                CellValue::Str(self.name),
                self.address.map_or(CellValue::Null, CellValue::Id),
                int(self.objects),
                int(self.shallow),
                int(self.retained),
                self.share.map_or(CellValue::Null, |(part, whole)| {
                    CellValue::Share(part, whole)
                }),
                self.finding.map_or(CellValue::Null, CellValue::Str),
            ],
            of,
        }
    }
}

fn section(what: String, numbers: Vec<u32>, rows: Vec<Row>) -> RowOf {
    RowOf::Section(Arc::new(Section {
        what,
        set: ObjectSet::new(numbers),
        rows,
    }))
}

/// A row with cells put in other places, and the rows under it too.
fn moved(row: Row, cells: fn(Vec<CellValue>) -> Vec<CellValue>) -> Row {
    let of = match row.of {
        RowOf::Section(made) => {
            let rows = made.rows.iter().map(|row| moved(row.clone(), cells));
            RowOf::Section(Arc::new(Section {
                what: made.what.clone(),
                set: made.set.clone(),
                rows: rows.collect(),
            }))
        }
        of => of,
    };
    Row {
        cells: cells(row.cells),
        of,
    }
}

/// A row of `reference_leak` in this report's columns.
pub(super) fn from_reference_leak(row: Row) -> Row {
    moved(row, |cells| {
        let finding = match (&cells[3], &cells[4]) {
            (CellValue::Int(referents), CellValue::Int(bytes)) => {
                CellValue::Str(format!("referents: {referents}, {bytes} bytes"))
            }
            _ => CellValue::Null,
        };
        let mut cells = cells;
        cells.truncate(3);
        cells.extend([CellValue::Null, CellValue::Null, CellValue::Null, finding]);
        cells
    })
}

/// What reports on one heap share.
pub(super) struct Report<'a, S> {
    snapshot: &'a S,
    dominator: &'a DominatorTree,
    heap: Heap<'a, S>,
    /// Every reference object with a referent, and whether another of its
    /// fields holds the referent too.
    referents: HashMap<u32, (u32, bool)>,
    /// The references whose referent does not count as held by them.
    weak: HashMap<u32, u32>,
    /// Where the walk that finds a component starts.
    roots: Vec<u32>,
}

impl<'a, S: Snapshot> Report<'a, S> {
    pub fn new(snapshot: &'a S, dominator: &'a DominatorTree) -> Self {
        let heap = Heap::new(snapshot, dominator);
        let references = classes_extending(&heap, "java.lang.ref.Reference");
        let count = snapshot.object_ids().0.len() as u32;
        let referents: HashMap<u32, (u32, bool)> =
            walk(OperationPhase::Analyzing, "objects", 0..count)
                .filter(|&number| references.contains(&snapshot.class_of(number)))
                .filter_map(|number| Some((number, heap.weak_referent(number)?)))
                .collect();
        let weak = clearable(&referents, referents.keys());
        let finalizing = |kind: &GcRootType| matches!(kind, GcRootType::Unknown(tag) if *tag == SUB_ROOT_FINALIZING);
        let mut roots: Vec<u32> = snapshot
            .root_records()
            .filter(|root| !finalizing(&root.root_type))
            .filter_map(|root| snapshot.number_of(root.object_id))
            .collect();
        roots.sort_unstable();
        roots.dedup();
        Self {
            snapshot,
            dominator,
            heap,
            referents,
            weak,
            roots,
        }
    }

    /// Follow references from `start` to objects not `seen`, except from a
    /// reference in `skipped` to its referent. Gives the objects reached.
    fn reach(&self, start: &[u32], seen: &mut [bool], skipped: &HashMap<u32, u32>) -> Vec<u32> {
        let mut reached = Vec::new();
        for &number in start {
            if !std::mem::replace(&mut seen[number as usize], true) {
                reached.push(number);
            }
        }
        let mut next = 0;
        while next < reached.len() && !stop_asked() {
            let from = reached[next];
            next += 1;
            let skip = skipped.get(&from);
            for to in self.snapshot.outgoing_numbers(from) {
                if Some(&to) != skip && !std::mem::replace(&mut seen[to as usize], true) {
                    reached.push(to);
                }
            }
        }
        reached
    }

    /// The component: `members` and what only they keep alive. What others
    /// hold by a weak reference alone is theirs.
    fn component(&self, members: &[u32]) -> Vec<u32> {
        let mut seen = vec![false; self.snapshot.object_ids().0.len()];
        for &number in members {
            seen[number as usize] = true;
        }
        self.reach(&self.roots, &mut seen, &self.weak);
        for &number in members {
            seen[number as usize] = false;
        }
        let mut component = self.reach(members, &mut seen, &HashMap::new());
        component.sort_unstable();
        component
    }

    fn bytes(&self, numbers: &[u32]) -> u64 {
        numbers.iter().map(|&n| self.snapshot.shallow_size(n)).sum()
    }

    /// A row for some objects with their number and size.
    fn counted(&self, name: String, numbers: Vec<u32>, rows: Vec<Row>, finding: String) -> Row {
        let cells = Cells {
            objects: Some(numbers.len() as u64),
            shallow: Some(self.bytes(&numbers)),
            finding: (!finding.is_empty()).then_some(finding),
            name: name.clone(),
            ..Cells::default()
        };
        cells.row(section(name, numbers, rows))
    }

    /// One row for each class of `numbers`, which ascend, largest shallow size
    /// first. `retained` adds what all the class's objects here keep alive.
    fn by_class(&self, numbers: &[u32], retained: bool) -> Vec<Row> {
        let mut classes: HashMap<ClassId, Vec<u32>> = HashMap::new();
        // Neighbours are often of one class.
        for alike in
            numbers.chunk_by(|&a, &b| self.snapshot.class_of(a) == self.snapshot.class_of(b))
        {
            let class = self.snapshot.class_of(alike[0]);
            classes.entry(class).or_default().extend(alike);
        }
        let mut classes: Vec<(Reverse<u64>, &str, ClassId, Vec<u32>)> = classes
            .into_iter()
            .map(|(class, numbers)| {
                let bytes = Reverse(self.bytes(&numbers));
                (bytes, self.heap.class_name(class), class, numbers)
            })
            .collect();
        classes.sort_unstable();
        let sizes = retained.then(|| {
            let places: HashMap<ClassId, usize> = classes
                .iter()
                .enumerate()
                .map(|(at, &(_, _, class, _))| (class, at))
                .collect();
            let mut left = numbers.iter().copied().peekable();
            let groups = (0..self.snapshot.object_ids().0.len() as u32).map(|number| {
                left.next_if_eq(&number)?;
                places.get(&self.snapshot.class_of(number)).copied()
            });
            retained_by_number(self.snapshot, classes.len(), groups)
        });
        classes
            .into_iter()
            .enumerate()
            .map(|(at, (Reverse(bytes), name, _, numbers))| {
                let cells = Cells {
                    name: name.to_string(),
                    objects: Some(numbers.len() as u64),
                    shallow: Some(bytes),
                    retained: sizes.as_ref().map(|sizes| sizes[at]),
                    ..Cells::default()
                };
                let what = format!("instances of {name} in the component");
                cells.row(section(what, numbers, Vec::new()))
            })
            .collect()
    }

    /// The sections of the report on `members`.
    pub fn sections(&self, members: &ObjectSet) -> Vec<Row> {
        let component = self.component(members.numbers());
        if stop_asked() {
            return Vec::new();
        }
        let classes = self.by_class(&component, false);
        let mut rows = vec![
            self.overview(members, &component, classes.len()),
            self.top_consumers(&component),
            self.counted(
                "retained set".to_string(),
                component.clone(),
                classes,
                String::new(),
            ),
            self.duplicate_text(&component),
        ];
        let not_yet = |name: &&str| {
            let cells = Cells {
                name: name.to_string(),
                finding: Some(NOT_AVAILABLE.to_string()),
                ..Cells::default()
            };
            cells.row(section(name.to_string(), Vec::new(), Vec::new()))
        };
        rows.extend(NOT_YET.iter().map(not_yet));
        rows.push(self.references(&component, "soft", "java.lang.ref.SoftReference"));
        rows.push(self.references(&component, "weak", "java.lang.ref.WeakReference"));
        rows.push(self.finalizers(&component));
        rows
    }

    fn overview(&self, members: &ObjectSet, component: &[u32], classes: usize) -> Row {
        let mut loaders: Vec<u64> = component
            .chunk_by(|&a, &b| self.snapshot.class_of(a) == self.snapshot.class_of(b))
            .map(|alike| self.snapshot.class_of(alike[0]))
            .collect::<HashSet<ClassId>>()
            .into_iter()
            .map(|class| self.snapshot.class(class).map_or(0, |c| c.class_loader_id))
            .collect();
        loaders.sort_unstable();
        loaders.dedup();
        let given = self.counted(
            "objects given".to_string(),
            members.numbers().to_vec(),
            Vec::new(),
            String::new(),
        );
        let found = format!("classes: {classes}, class loaders: {}", loaders.len());
        let loader_rows = loaders.iter().map(|&id| {
            let number = self.snapshot.number_of(id).filter(|_| id != 0);
            let name = loader_name(self.snapshot, id);
            let cells = Cells {
                name: name.clone(),
                address: number.map(|_| id),
                ..Cells::default()
            };
            cells.row(section(name, number.into_iter().collect(), Vec::new()))
        });
        let objects = loaders.iter().filter(|&&id| id != 0);
        let objects = objects.filter_map(|&id| self.snapshot.number_of(id));
        let loaders = Cells {
            name: "class loaders".to_string(),
            objects: Some(loaders.len() as u64),
            ..Cells::default()
        };
        let what = "the class loaders of the component's classes".to_string();
        let loaders = loaders.row(section(what, objects.collect(), loader_rows.collect()));
        let bytes = self.bytes(component);
        let cells = Cells {
            name: "overview".to_string(),
            objects: Some(component.len() as u64),
            shallow: Some(bytes),
            retained: Some(bytes),
            share: Some((bytes, self.snapshot.total_shallow_size())),
            finding: Some(found),
            ..Cells::default()
        };
        let what = "the component".to_string();
        cells.row(section(what, component.to_vec(), vec![given, loaders]))
    }

    fn top_consumers(&self, component: &[u32]) -> Row {
        let set = ObjectSet::new(component.to_vec());
        let top = Consumers::new(
            self.snapshot,
            self.dominator,
            Some(&set),
            consumers::THRESHOLD,
        );
        let objects = top.objects().map(|number| {
            let cells = Cells {
                name: self.heap.label(number),
                address: Some(self.heap.id(number)),
                objects: Some(1),
                shallow: Some(self.snapshot.shallow_size(number)),
                retained: Some(top.retained(number)),
                share: Some((top.retained(number), top.total)),
                ..Cells::default()
            };
            cells.row(RowOf::Node(number, Arc::default()))
        });
        // name, objects, shallow, retained, share
        let group = |rows: Vec<Row>| {
            let place = |cells: Vec<CellValue>| {
                let mut cells = cells;
                cells.insert(1, CellValue::Null);
                cells.push(CellValue::Null);
                cells
            };
            rows.into_iter().map(|row| moved(row, place)).collect()
        };
        // package, retained, share, objects
        let package = |row: Row| {
            moved(row, |cells| {
                let mut cells = cells;
                let objects = cells.pop().unwrap_or(CellValue::Null);
                cells.splice(1..1, [CellValue::Null, objects, CellValue::Null]);
                cells.push(CellValue::Null);
                cells
            })
        };
        let parts: [(&str, Vec<Row>); 4] = [
            ("biggest objects", objects.collect()),
            ("biggest classes", group(top.by_class())),
            ("biggest class loaders", group(top.by_class_loader())),
            (
                "biggest packages",
                top.by_package().into_iter().map(package).collect(),
            ),
        ];
        let parts = parts.into_iter().map(|(name, rows)| {
            let cells = Cells {
                name: name.to_string(),
                finding: rows
                    .is_empty()
                    .then(|| format!("none retains more than {} %", consumers::THRESHOLD)),
                ..Cells::default()
            };
            let what = "the component's top dominators".to_string();
            cells.row(section(what, top.top.clone(), rows))
        });
        let cells = Cells {
            name: "top consumers".to_string(),
            objects: Some(top.top.len() as u64),
            shallow: Some(self.bytes(&top.top)),
            retained: Some(top.total),
            ..Cells::default()
        };
        let what = "the component's top dominators".to_string();
        cells.row(section(what, top.top.clone(), parts.collect()))
    }

    /// The bytes of a text array, none for a `char[]` that is blank as MAT sees
    /// it: its first 1024 characters are zero. `None` if they were not kept.
    fn content(&self, array: u32) -> Option<&[u8]> {
        let object = self.snapshot.object(self.heap.id(array))?;
        let ObjectKind::PrimitiveArray {
            element_type,
            length,
        } = object.kind()
        else {
            return None;
        };
        let data = object.field_data();
        if data.is_empty() && length != 0 {
            return None;
        }
        let blank =
            element_type == field_types::CHAR && data.iter().take(2 * 1024).all(|&byte| byte == 0);
        Some(if blank { &[] } else { data })
    }

    /// The text of an array: of a `char[]`, or of the string that holds it.
    fn text(&self, array: u32, holder: u32) -> Option<String> {
        if array == holder {
            char_array_text(self.snapshot, self.heap.id(array))
        } else {
            extract_string_value(self.snapshot, self.heap.id(holder))
        }
    }

    /// Arrays of equal text: every `char[]`, and the `byte[]` of strings. Other
    /// byte arrays are not text.
    fn duplicate_text(&self, component: &[u32]) -> Row {
        const NAME: &str = "duplicate strings";
        if !self.snapshot.values_available() {
            let cells = Cells {
                name: NAME.to_string(),
                finding: Some(NOT_AVAILABLE.to_string()),
                ..Cells::default()
            };
            return cells.row(section(NAME.to_string(), Vec::new(), Vec::new()));
        }
        // (two hashes of the class and content, array, what its text is read
        // from). Equal hashes are taken as equal text: reading the arrays a
        // second time, in hash order, would bring in the whole dump.
        let mut arrays: Vec<([u64; 2], u32, u32)> = Vec::new();
        let mut kinds: HashMap<ClassId, TextClass> = HashMap::new();
        let mut kind = |number: u32| {
            let class = self.snapshot.class_of(number);
            *kinds
                .entry(class)
                .or_insert_with(|| match self.heap.class_name(class) {
                    "char[]" => TextClass::Chars,
                    "byte[]" => TextClass::Bytes,
                    "java.lang.String" => TextClass::String,
                    _ => TextClass::Other,
                })
        };
        let hashed = |array: u32, holder: u32| {
            let content = self.content(array)?;
            let class = self.snapshot.class_of(array);
            let hash = |seed: u8| {
                let mut hasher = DefaultHasher::new();
                (seed, class, content).hash(&mut hasher);
                hasher.finish()
            };
            Some(([hash(0), hash(1)], array, holder))
        };
        for &number in walk(OperationPhase::Analyzing, "objects", component.iter()) {
            match kind(number) {
                TextClass::Chars => arrays.extend(hashed(number, number)),
                TextClass::String => {
                    // The only byte array a string refers to is its value.
                    let array = self.snapshot.outgoing_numbers(number).find(|&array| {
                        kind(array) == TextClass::Bytes && component.binary_search(&array).is_ok()
                    });
                    arrays.extend(array.and_then(|array| hashed(array, number)));
                }
                TextClass::Bytes | TextClass::Other => {}
            }
        }
        arrays.sort_unstable();
        // Strings can share an array.
        arrays.dedup_by_key(|&mut (_, array, _)| array);

        let mut groups: Vec<(Reverse<u64>, String, ClassId, Vec<u32>)> = Vec::new();
        for alike in arrays.chunk_by(|a, b| a.0 == b.0) {
            if alike.len() < DUPLICATES {
                continue;
            }
            let (_, first, holder) = alike[0];
            let text = self.text(first, holder).unwrap_or_default();
            let class = self.snapshot.class_of(first);
            let arrays: Vec<u32> = alike.iter().map(|&(_, array, _)| array).collect();
            groups.push((Reverse(self.bytes(&arrays)), text, class, arrays));
        }
        groups.sort_unstable();

        let mut all = Vec::new();
        let rows: Vec<Row> = groups
            .into_iter()
            .map(|(_, text, class, arrays)| {
                all.extend(&arrays);
                let length = text.chars().count();
                let name = if length > SHOWN_TEXT {
                    let start: String = text.chars().take(SHOWN_TEXT).collect();
                    format!("{start}... ({length} characters)")
                } else {
                    text
                };
                let class = self.heap.class_name(class).to_string();
                self.counted(name, arrays, Vec::new(), class)
            })
            .collect();
        let finding = match rows.len() {
            0 => format!("no text is held {DUPLICATES} times or more"),
            count => format!("texts held {DUPLICATES} times or more: {count}"),
        };
        self.counted(NAME.to_string(), all, rows, finding)
    }

    /// What the component's references of one strength keep alive.
    fn references(&self, component: &[u32], strength: &str, class: &str) -> Row {
        let name = format!("{strength} references");
        let classes = classes_extending(&self.heap, class);
        let references: Vec<u32> = component
            .iter()
            .copied()
            .filter(|&number| classes.contains(&self.snapshot.class_of(number)))
            .collect();
        if references.is_empty() {
            return self.counted(name, references, Vec::new(), "none".to_string());
        }
        let referents = references.iter().filter_map(|n| self.referents.get(n));
        let mut referents: Vec<u32> = referents.map(|&(referent, _)| referent).collect();
        referents.sort_unstable();
        referents.dedup();

        // What is not reached without following these references.
        let roots: HashSet<u32> = self
            .snapshot
            .root_object_ids()
            .filter_map(|id| self.snapshot.number_of(id))
            .collect();
        let roots: Vec<u32> = roots.into_iter().collect();
        let mut seen = vec![false; self.snapshot.object_ids().0.len()];
        let skipped = clearable(&self.referents, &references);
        self.reach(&roots, &mut seen, &skipped);
        let only: Vec<u32> = (0..seen.len() as u32)
            .filter(|&number| !seen[number as usize])
            .collect();
        // Referents that the references keep alive in another way.
        let kept = retained_set(self.snapshot, &references);
        let strong: Vec<u32> = referents
            .iter()
            .copied()
            .filter(|number| seen[*number as usize] && kept.binary_search(number).is_ok())
            .collect();

        let part = |name: &str, numbers: Vec<u32>, retained: bool| {
            let rows = self.by_class(&numbers, retained);
            self.counted(name.to_string(), numbers, rows, String::new())
        };
        let finding = if strong.is_empty() {
            format!("referents: {}", referents.len())
        } else {
            format!(
                "referents: {}, possible leak: {} held strongly by their references",
                referents.len(),
                strong.len()
            )
        };
        let leak = (!strong.is_empty()).then(|| {
            let input = ObjectSet::new(references.clone());
            reference_leak::table(self.snapshot, self.dominator, &input, MAX_PATHS)
        });
        let mut rows = vec![
            part("references by class", references.clone(), true),
            part("referents by class", referents, false),
            part(&format!("kept only by {name}"), only, false),
            part("referents held strongly by their references", strong, false),
        ];
        rows.extend(leak.into_iter().flatten().map(from_reference_leak));
        self.counted(name, references, rows, finding)
    }

    fn finalizers(&self, component: &[u32]) -> Row {
        let name = "objects with a finalizer".to_string();
        let classes = classes_extending(&self.heap, "java.lang.ref.Finalizer");
        let mut finalizers = (0..self.snapshot.object_ids().0.len() as u32)
            .filter(|&number| classes.contains(&self.snapshot.class_of(number)));
        if finalizers.next().is_none() {
            let cells = Cells {
                name: name.clone(),
                finding: Some("the heap has no java.lang.ref.Finalizer objects".to_string()),
                ..Cells::default()
            };
            return cells.row(section(name, Vec::new(), Vec::new()));
        }
        let mut objects: Vec<u32> = self
            .referents
            .iter()
            .filter(|(&reference, _)| classes.contains(&self.snapshot.class_of(reference)))
            .map(|(_, &(referent, _))| referent)
            .filter(|referent| component.binary_search(referent).is_ok())
            .collect();
        objects.sort_unstable();
        objects.dedup();
        let rows = self.by_class(&objects, false);
        let finding = if objects.is_empty() { "none" } else { "" };
        self.counted(name, objects, rows, finding.to_string())
    }
}

/// Each of `references` that is the only field of it to hold its referent.
fn clearable<'a>(
    referents: &HashMap<u32, (u32, bool)>,
    references: impl IntoIterator<Item = &'a u32>,
) -> HashMap<u32, u32> {
    references
        .into_iter()
        .filter_map(|reference| {
            let &(referent, held) = referents.get(reference)?;
            (!held).then_some((*reference, referent))
        })
        .collect()
}

/// The class of this name and those below it.
fn classes_extending<S: Snapshot>(heap: &Heap<'_, S>, name: &str) -> HashSet<ClassId> {
    heap.snapshot
        .classes()
        .map(|class| class.class_obj_id)
        .filter(|&class| heap.extends(class, name))
        .collect()
}

/// A report on each class loader whose top dominators retain at least `percent`
/// of the heap, largest first.
pub(super) fn top_components<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
    percent: u32,
) -> Vec<Row> {
    let report = Report::new(snapshot, dominator);
    let loaders = Consumers::new(snapshot, dominator, None, percent)
        .with_those_at_limit()
        .by_class_loader();
    walk(OperationPhase::Analyzing, "components", loaders.iter())
        .filter_map(|row| {
            let RowOf::Section(loader) = &row.of else {
                return None;
            };
            let mut cells = row.cells.clone();
            cells.insert(1, CellValue::Null);
            cells.push(CellValue::Null);
            Some(Row {
                cells,
                of: RowOf::Section(Arc::new(Section {
                    what: loader.what.clone(),
                    set: loader.set.clone(),
                    rows: report.sections(&loader.set),
                })),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::build_dominator_tree;
    use crate::hprof::{GcRoot, HeapObject, ObjectGraph, ObjectKind};

    #[test]
    fn a_component_leaves_out_what_others_hold_and_says_what_it_cannot_tell() {
        let mut graph = ObjectGraph::new(8);
        // 2 alone holds 3; 1 and 2 both hold 4.
        for (id, references) in [(1, vec![2, 4]), (2, vec![3, 4]), (3, vec![]), (4, vec![])] {
            let object = HeapObject {
                id,
                class_id: 0,
                shallow_size: 16,
                references,
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            };
            graph.objects.insert(id, object);
        }
        graph.gc_roots.push(GcRoot {
            object_id: 1,
            root_type: GcRootType::StickyClass,
        });
        let dominator = build_dominator_tree(&graph);
        let number = |id| Snapshot::number_of(&graph, id).unwrap();

        let rows = Report::new(&graph, &dominator).sections(&ObjectSet::new(vec![number(2)]));

        let RowOf::Section(component) = &rows[0].of else {
            panic!("the overview stands for the component");
        };
        assert_eq!(component.set, ObjectSet::new(vec![number(2), number(3)]));
        assert_eq!(rows[0].cells[3], CellValue::Int(32));
        for name in NOT_YET {
            let row = rows
                .iter()
                .find(|row| row.cells[0] == CellValue::Str(name.to_string()))
                .unwrap();
            assert_eq!(row.cells[6], CellValue::Str(NOT_AVAILABLE.to_string()));
        }
    }
}
