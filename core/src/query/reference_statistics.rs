//! Reference statistics: what the soft, weak, phantom and finalizer references
//! keep alive. See docs/parity/specs/P4-19-reference-statistics.md.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::leaks::Heap;
use super::registry::{column, Column, ColumnKind, ObjectSet, Row, RowOf, Section};
use super::CellValue;
use crate::graph::{retained_set, DominatorTree};
use crate::hprof::{ClassId, FieldValue};
use crate::operation::{stop_asked, walk, OperationPhase};
use crate::snapshot::Snapshot;

pub(super) const COLUMNS: &[Column] = &[
    column("name", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, false),
    column("shallow_size", ColumnKind::Bytes, false),
];

const REFERENCE: &str = "java.lang.ref.Reference";

/// What some references keep alive. Each list holds object numbers, ascending.
pub(super) struct Parts {
    /// The referents, each once.
    pub referents: Vec<u32>,
    /// What is not reached without following the referent fields.
    pub only: Vec<u32>,
    /// Referents the references keep alive in another way.
    pub strong: Vec<u32>,
}

/// The parts for `references`, ascending. `referent` gives a reference's
/// referent, and whether another of its fields holds it too.
pub(super) fn parts<S: Snapshot>(
    snapshot: &S,
    references: &[u32],
    referent: impl Fn(u32) -> Option<(u32, bool)>,
) -> Parts {
    let mut skipped = HashMap::new();
    let mut referents = Vec::new();
    for &reference in references {
        if let Some((to, held)) = referent(reference) {
            referents.push(to);
            if !held {
                skipped.insert(reference, to);
            }
        }
    }
    referents.sort_unstable();
    referents.dedup();

    let mut seen = vec![false; snapshot.object_ids().0.len()];
    let mut stack: Vec<u32> = Vec::new();
    for number in snapshot
        .root_object_ids()
        .filter_map(|id| snapshot.number_of(id))
    {
        if !std::mem::replace(&mut seen[number as usize], true) {
            stack.push(number);
        }
    }
    while let Some(from) = stack.pop() {
        if stop_asked() {
            break;
        }
        let skip = skipped.get(&from);
        for to in snapshot.outgoing_numbers(from) {
            if Some(&to) != skip && !std::mem::replace(&mut seen[to as usize], true) {
                stack.push(to);
            }
        }
    }

    let only = (0..seen.len() as u32)
        .filter(|&number| !seen[number as usize])
        .collect();
    let kept = retained_set(snapshot, references);
    let strong = referents
        .iter()
        .copied()
        .filter(|&number| seen[number as usize] && kept.binary_search(&number).is_ok())
        .collect();
    Parts {
        referents,
        only,
        strong,
    }
}

/// The class of this name and those below it.
pub(super) fn classes_extending<S: Snapshot>(heap: &Heap<'_, S>, name: &str) -> HashSet<ClassId> {
    heap.snapshot
        .classes()
        .map(|class| class.class_obj_id)
        .filter(|&class| heap.extends(class, name))
        .collect()
}

/// The instances of the class `name` and of its subclasses. A heap without
/// the class has none, which MAT answers with empty tables.
pub(super) fn instances<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
    name: &str,
) -> Vec<u32> {
    let classes = classes_extending(&Heap::new(snapshot, dominator), name);
    (0..snapshot.object_ids().0.len() as u32)
        .filter(|&number| classes.contains(&snapshot.class_of(number)))
        .collect()
}

/// One row for each part, with a row for each of its classes, and a note if
/// some referents are not in the dump. `references` ascend.
pub(super) fn table<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
    references: &[u32],
    attribute: &str,
) -> Result<(Vec<Row>, Option<String>), String> {
    if !snapshot.values_available() {
        return Err("not available: the dump cannot be read, so referents are unknown".into());
    }
    let heap = Heap::new(snapshot, dominator);
    let mut found = HashMap::new();
    let mut missing = 0u64;
    for &reference in walk(OperationPhase::Analyzing, "references", references.iter()) {
        let id = snapshot.object_ids().0[reference as usize];
        let Some(object) = snapshot.object(id) else {
            return Err("not available: a reference of this dump cannot be read".into());
        };
        let fields = snapshot.fields(object);
        let referent = match fields.iter().find(|(name, _)| name == attribute) {
            Some((_, FieldValue::ObjectRef(Some(to)))) => {
                let number = snapshot.number_of(*to);
                missing += u64::from(number.is_none());
                number
            }
            Some(_) => None,
            // Some agent dumps have no such field.
            None => unnamed_referent(&heap, reference),
        };
        if let Some(referent) = referent {
            let held = fields.iter().any(|(name, value)| {
                name != attribute
                    && matches!(value, FieldValue::ObjectRef(Some(to))
                        if snapshot.number_of(*to) == Some(referent))
            });
            found.insert(reference, (referent, held));
        }
    }
    let Parts {
        referents,
        only,
        strong,
    } = parts(snapshot, references, |number| found.get(&number).copied());
    let rows = vec![
        part(snapshot, "referents", referents),
        part(snapshot, "retained only through the referent fields", only),
        part(
            snapshot,
            "referents held strongly by their references",
            strong,
        ),
    ];
    let note = (missing > 0).then(|| format!("{missing} referents are not in the dump"));
    Ok((rows, note))
}

/// For a `Reference` without the field: what it references that is not its
/// class, another reference or a queue.
fn unnamed_referent<S: Snapshot>(heap: &Heap<'_, S>, reference: u32) -> Option<u32> {
    let snapshot = heap.snapshot;
    if !heap.extends(snapshot.class_of(reference), REFERENCE) {
        return None;
    }
    let class = snapshot.number_of(snapshot.class_of(reference));
    snapshot.outgoing_numbers(reference).find(|&to| {
        let of = snapshot.class_of(to);
        Some(to) != class
            && !heap.extends(of, REFERENCE)
            && !heap.extends(of, "java.lang.ref.ReferenceQueue")
    })
}

fn row<S: Snapshot>(snapshot: &S, name: &str, numbers: Vec<u32>, rows: Vec<Row>) -> (u64, Row) {
    let shallow: u64 = numbers.iter().map(|&n| snapshot.shallow_size(n)).sum();
    let cells = vec![
        CellValue::Str(name.to_string()),
        CellValue::Int(numbers.len() as i64),
        CellValue::Int(shallow as i64),
    ];
    let of = RowOf::Section(Arc::new(Section {
        what: name.to_string(),
        set: ObjectSet::new(numbers),
        rows,
    }));
    (shallow, Row { cells, of })
}

/// A row for `numbers`, with a row for each of their classes, the largest
/// shallow size first.
fn part<S: Snapshot>(snapshot: &S, name: &str, numbers: Vec<u32>) -> Row {
    let mut classes: HashMap<ClassId, Vec<u32>> = HashMap::new();
    for &number in &numbers {
        classes
            .entry(snapshot.class_of(number))
            .or_default()
            .push(number);
    }
    let mut below: Vec<(Reverse<u64>, &str, ClassId, Row)> = classes
        .into_iter()
        .map(|(class, numbers)| {
            let name = snapshot.class_name(class).unwrap_or("<unknown>");
            let (shallow, row) = row(snapshot, name, numbers, Vec::new());
            (Reverse(shallow), name, class, row)
        })
        .collect();
    below.sort_by_key(|&(shallow, name, class, _)| (shallow, name, class));
    let below = below.into_iter().map(|class| class.3).collect();
    row(snapshot, name, numbers, below).1
}
