//! `finalizer_overview`: is finalization stuck or falling behind?
//! See docs/parity/specs/P4-20-finalizers.md.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::leaks::Heap;
use super::overview::{subclasses, NOT_AVAILABLE};
use super::reference_statistics::{classes_extending, instances};
use super::registry::{column, Column, ColumnKind, Row, RowOf, Section};
use super::{threads, CellValue, ObjectSet};
use crate::graph::DominatorTree;
use crate::hprof::{ClassId, FieldValue, ObjectId};
use crate::snapshot::Snapshot;

/// Those of `thread_overview`, then what only the rows of one class have.
pub(super) const COLUMNS: &[Column] = &[
    column("object", ColumnKind::Text, false),
    column("name", ColumnKind::Text, false),
    column("shallow_size", ColumnKind::Bytes, false),
    column("retained_size", ColumnKind::Bytes, false),
    column("max_locals_retained", ColumnKind::Bytes, false),
    column("context_class_loader", ColumnKind::Text, false),
    column("is_daemon", ColumnKind::Text, false),
    column("priority", ColumnKind::Count, false),
    column("state", ColumnKind::Text, false),
    column("state_value", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, false),
    column("min_retained_size", ColumnKind::Bytes, false),
];

const FINALIZER: &str = "java.lang.ref.Finalizer";
const QUEUE: &str = "java.lang.ref.ReferenceQueue";
const LOCK: &str = "java.lang.ref.ReferenceQueue$Lock";

/// The five parts. A part the dump cannot answer says so in its name.
pub(super) fn overview<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
) -> Result<Vec<Row>, String> {
    if !snapshot.values_available() {
        return Err(format!(
            "{NOT_AVAILABLE}: the dump cannot be read, so the queue is unknown"
        ));
    }
    let finalizer = class_named(snapshot, FINALIZER);
    let threads = finalizer_threads(snapshot, dominator, finalizer.is_some());
    let no_thread = (threads.is_empty()).then_some("no finalizer thread");

    let (processing, ready) = (
        in_processing(snapshot, dominator, &threads),
        finalizer.and_then(|class| queued(snapshot, class)),
    );
    let no_queue = ready
        .is_none()
        .then_some("no java.lang.ref.Finalizer queue");
    let ready = ready.unwrap_or_default();

    let mut thread_rows =
        threads::thread_overview(snapshot, dominator, Some(&ObjectSet::new(threads.clone())))?;
    for row in &mut thread_rows {
        row.cells.resize(COLUMNS.len(), CellValue::Null);
    }
    let mut locals = Vec::new();
    for &thread in &threads {
        let id = snapshot.object_ids().0[thread as usize];
        if let Some(number) =
            reference(snapshot, id, "threadLocals").and_then(|to| snapshot.number_of(to))
        {
            locals.push(number);
        }
    }

    let objects = |numbers: &[u32]| -> Vec<Row> {
        numbers
            .iter()
            .map(|&number| object(snapshot, dominator, number))
            .collect()
    };
    Ok(vec![
        part(
            snapshot,
            "in processing",
            no_thread,
            processing.clone(),
            objects(&processing),
        ),
        part(
            snapshot,
            "ready for finalizer",
            no_queue,
            ready.clone(),
            objects(&ready),
        ),
        part(
            snapshot,
            "ready for finalizer by class",
            no_queue,
            ready.clone(),
            by_class(snapshot, dominator, &ready),
        ),
        part(
            snapshot,
            "finalizer threads",
            no_thread,
            threads,
            thread_rows,
        ),
        part(
            snapshot,
            "finalizer thread locals",
            no_thread,
            locals.clone(),
            objects(&locals),
        ),
    ])
}

fn part(
    snapshot: &impl Snapshot,
    name: &str,
    missing: Option<&str>,
    numbers: Vec<u32>,
    rows: Vec<Row>,
) -> Row {
    let mut cells = vec![CellValue::Null; COLUMNS.len()];
    match missing {
        Some(why) => cells[0] = CellValue::Str(format!("{name}: {NOT_AVAILABLE} ({why})")),
        None => {
            cells[0] = CellValue::Str(name.to_string());
            let shallow: u64 = numbers.iter().map(|&n| snapshot.shallow_size(n)).sum();
            cells[2] = CellValue::Int(shallow as i64);
            cells[10] = CellValue::Int(numbers.len() as i64);
        }
    }
    let of = RowOf::Section(Arc::new(Section {
        what: name.to_string(),
        set: ObjectSet::new(numbers),
        rows,
    }));
    Row::new(cells, of)
}

fn object(snapshot: &impl Snapshot, dominator: &DominatorTree, number: u32) -> Row {
    let mut row = threads::object_row(snapshot, dominator, number, None);
    row.cells.resize(COLUMNS.len(), CellValue::Null);
    row
}

/// A row for each class of `numbers`, with what its objects retain at least,
/// the largest first.
fn by_class(snapshot: &impl Snapshot, dominator: &DominatorTree, numbers: &[u32]) -> Vec<Row> {
    let mut places: HashMap<ClassId, usize> = HashMap::new();
    let mut classes: Vec<(ClassId, Vec<u32>)> = Vec::new();
    let mut of: HashMap<u32, usize> = HashMap::new();
    for &number in numbers {
        let class = snapshot.class_of(number);
        let place = *places.entry(class).or_insert_with(|| {
            classes.push((class, Vec::new()));
            classes.len() - 1
        });
        classes[place].1.push(number);
        of.insert(number, place);
    }
    let retained =
        dominator.min_retained_sizes(classes.len(), |number| [of.get(&number).copied(), None]);
    let mut found: Vec<_> = classes.into_iter().zip(retained).collect();
    found.sort_by_key(|&((class, _), retained)| (Reverse(retained), class));
    found
        .into_iter()
        .map(|((class, numbers), retained)| {
            let name = snapshot.class_name(class).unwrap_or("<unknown>");
            let mut row = part(snapshot, name, None, numbers, Vec::new());
            row.cells[11] = CellValue::Int(retained as i64);
            row
        })
        .collect()
}

fn class_named(snapshot: &impl Snapshot, name: &str) -> Option<ClassId> {
    let mut classes = snapshot.classes();
    let found = classes.find(|class| class.name.as_deref() == Some(name));
    found.map(|class| class.class_obj_id)
}

/// The object the field `name` of `id` holds.
fn reference(snapshot: &impl Snapshot, id: ObjectId, name: &str) -> Option<ObjectId> {
    match snapshot.field(snapshot.object(id)?, name)? {
        FieldValue::ObjectRef(to) => to,
        _ => None,
    }
}

/// In address order.
fn finalizer_threads<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
    has_finalizer: bool,
) -> Vec<u32> {
    let mut found = Vec::new();
    let wanted = if has_finalizer {
        found = instances(
            snapshot,
            dominator,
            "java.lang.ref.Finalizer$FinalizerThread",
        );
        "Secondary finalizer"
    } else {
        // IBM's JVMs have no Finalizer class.
        "Finalizer thread"
    };
    let classes = subclasses(snapshot, "java.lang.Thread");
    found.extend(
        (0..snapshot.object_ids().0.len() as u32)
            .filter(|&number| classes.contains(&snapshot.class_of(number)))
            .filter(|&number| threads::thread_name(snapshot, number).as_deref() == Some(wanted)),
    );
    found.sort_unstable();
    found.dedup();
    found
}

/// What the finalizer threads are working on, in address order. If a frame
/// holds a `Finalizer`, the referents of those; else all the frames hold but
/// the thread and its queue.
fn in_processing<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
    threads: &[u32],
) -> Vec<u32> {
    let finalizers: HashSet<ClassId> =
        classes_extending(&Heap::new(snapshot, dominator), FINALIZER);
    let mut found = Vec::new();
    for (thread, held) in threads::locals(snapshot, threads) {
        let references: Vec<u32> = held
            .iter()
            .copied()
            .filter(|&number| finalizers.contains(&snapshot.class_of(number)))
            .collect();
        if references.is_empty() {
            found.extend(held.into_iter().filter(|&number| {
                let class = snapshot.class_name(snapshot.class_of(number));
                number != thread && class != Some(QUEUE) && class != Some(LOCK)
            }));
        } else {
            found.extend(references.into_iter().filter_map(|number| {
                let id = snapshot.object_ids().0[number as usize];
                snapshot.number_of(reference(snapshot, id, "referent")?)
            }));
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// The referents waiting in `Finalizer.queue`, next first, each once. `None`
/// if the dump holds no such queue.
fn queued(snapshot: &impl Snapshot, finalizer: ClassId) -> Option<Vec<u32>> {
    let queue = snapshot
        .statics(finalizer)
        .iter()
        .find_map(|(name, value)| match value {
            FieldValue::ObjectRef(Some(to)) if name == "queue" => Some(*to),
            _ => None,
        })?;
    snapshot.object(queue)?;
    let mut at = reference(snapshot, queue, "head");
    let (mut passed, mut taken, mut found) = (HashSet::new(), HashSet::new(), Vec::new());
    while let Some(link) = at {
        // The last one names itself, and a damaged list could loop.
        if !passed.insert(link) {
            break;
        }
        if let Some(number) =
            reference(snapshot, link, "referent").and_then(|to| snapshot.number_of(to))
        {
            if taken.insert(number) {
                found.push(number);
            }
        }
        // `Finalizer` has a `next` of its own, for the list of all finalizers.
        // The queue links through `Reference.next`, which comes after it.
        at = snapshot.object(link).and_then(|object| {
            let fields = snapshot.fields(object);
            match fields.iter().rfind(|(name, _)| name == "next")? {
                (_, FieldValue::ObjectRef(to)) => *to,
                _ => None,
            }
        });
    }
    Some(found)
}
