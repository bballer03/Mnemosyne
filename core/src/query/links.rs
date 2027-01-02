//! The references behind the rows of an object list: what a row opens to, and
//! what is said of a row beside its cells.
//!
//! See docs/parity/specs/P2-10-12-object-trees.md.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use super::synth::synth_to_string;
use super::CellValue;
use crate::analysis::string_analysis::TEXT_CLASSES;
use crate::hprof::{FieldValue, GcRootType};
use crate::snapshot::Snapshot;

/// A label of array places is cut after about this many characters.
const LABEL_CHARS: usize = 150;
/// Only this many places of an array are searched.
pub(super) const ARRAY_PLACES: usize = 1 << 20;

/// What is said of one row of an object list.
#[derive(Debug, Clone, Default, Serialize)]
pub struct About {
    /// The fields that make the link to the row above, joined with commas,
    /// and followed by "of" where the row is the one that holds them.
    /// `None` at the top, and where the dump cannot say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// The text of a string or `char[]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The kinds of GC root the object is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<&'static str>,
    /// How many rows the row opens to.
    pub children: usize,
}

/// The objects the object `number` references, or those that reference it.
pub(super) fn referenced(snapshot: &impl Snapshot, number: u32, inbound: bool) -> Vec<u32> {
    let id = snapshot.object_ids().0[number as usize];
    let ids = if inbound {
        snapshot.inbounds(id)
    } else {
        snapshot.outbounds(id)
    };
    ids.into_iter()
        .filter_map(|id| snapshot.number_of(id))
        .collect()
}

/// Whether [`referenced`] has anything, found without making it.
pub(super) fn any(snapshot: &impl Snapshot, number: u32, inbound: bool) -> bool {
    if inbound {
        !snapshot
            .inbounds(snapshot.object_ids().0[number as usize])
            .is_empty()
    } else {
        snapshot.outgoing_numbers(number).next().is_some()
    }
}

/// [`About`] each of the objects `rows`, which are under `parent`.
pub(super) fn about(
    snapshot: &impl Snapshot,
    parent: Option<u32>,
    inbound: bool,
    rows: &[u32],
) -> Vec<About> {
    let ids = snapshot.object_ids();
    let mut fields: HashMap<u32, String> = HashMap::new();
    let locals = thread_locals(snapshot);
    match parent {
        Some(parent) if !inbound => {
            // One pass over the parent serves every row.
            fields = links(snapshot, parent, rows, &locals);
        }
        Some(parent) => {
            for &row in rows {
                fields.extend(
                    links(snapshot, row, &[parent], &locals)
                        .into_values()
                        .map(|label| (row, format!("{label} of"))),
                );
            }
        }
        None => {}
    }
    let mut roots: BTreeMap<u64, Vec<&'static str>> = rows
        .iter()
        .map(|&row| (ids.0[row as usize], Vec::new()))
        .collect();
    for root in snapshot.root_records() {
        if let Some(kinds) = roots.get_mut(&root.object_id) {
            let kind = root_name(&root.root_type);
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
    }
    rows.iter()
        .map(|&row| {
            let id = ids.0[row as usize];
            let class = snapshot.class_name(snapshot.class_of(row)).unwrap_or("");
            let text = class == "char[]" || TEXT_CLASSES.contains(&class);
            let value = match (text && snapshot.class(id).is_none())
                .then(|| synth_to_string(snapshot, id))
            {
                Some(CellValue::Str(value)) => Some(value),
                _ => None,
            };
            About {
                field: fields.get(&row).cloned(),
                value,
                roots: roots.get(&id).cloned().unwrap_or_default(),
                children: if inbound {
                    snapshot.inbounds(id).len()
                } else {
                    snapshot.outbounds(id).len()
                },
            }
        })
        .collect()
}

/// For each thread object, the locals it keeps alive and what kind each is.
pub(super) type ThreadLocals = HashMap<u64, Vec<(u64, &'static str)>>;

pub(super) fn thread_locals(snapshot: &impl Snapshot) -> ThreadLocals {
    let threads: HashMap<u32, u64> = snapshot
        .gc_roots()
        .iter()
        .filter_map(|root| match root.root_type {
            GcRootType::ThreadObject { thread_serial, .. } if root.object_id != 0 => {
                Some((thread_serial, root.object_id))
            }
            _ => None,
        })
        .collect();
    let mut locals = ThreadLocals::new();
    for root in snapshot.gc_roots() {
        let thread = root.root_type.thread_context();
        let Some(&thread) = thread.and_then(|serial| threads.get(&serial)) else {
            continue;
        };
        let name = match root.root_type {
            GcRootType::JavaFrame { .. } => "<Java Local>",
            GcRootType::JniLocal { .. } => "<JNI Local>",
            GcRootType::NativeStack { .. } => "<Native Stack>",
            _ => "<Thread Block>",
        };
        let of_thread = locals.entry(thread).or_default();
        // A thread can hold one object in several frames.
        if !of_thread.contains(&(root.object_id, name)) {
            of_thread.push((root.object_id, name));
        }
    }
    locals
}

/// Every reference `holder` has, as the address referenced and the name of the
/// reference. Only the first `places` places of an array are
/// named, and only those that hold an address `wanted` says yes to.
pub(super) fn each_reference(
    snapshot: &impl Snapshot,
    holder: u32,
    wanted: impl Fn(u64) -> bool,
    places: usize,
    locals: &ThreadLocals,
    mut name: impl FnMut(u64, &str),
) {
    let id = snapshot.object_ids().0[holder as usize];
    // The class of an object is its first reference.
    let class_of = snapshot.class_of(holder);
    if snapshot.number_of(class_of).is_some() {
        name(class_of, "<class>");
    }
    // A thread's locals are named before its fields.
    for &(target, kind) in locals.get(&id).into_iter().flatten() {
        name(target, kind);
    }
    if let Some(class) = snapshot.class(id) {
        // No superclass is written as 0, which is also the bootstrap loader.
        if class.super_class_id != 0 {
            name(class.super_class_id, "<super>");
        }
        name(class.class_loader_id, "<classloader>");
        for (field, value) in snapshot.statics(class.class_obj_id) {
            if let &FieldValue::ObjectRef(Some(target)) = value {
                name(target, field);
            }
        }
    } else if let Some(object) = snapshot.object(id) {
        for (field, value) in snapshot.fields(object) {
            if let FieldValue::ObjectRef(Some(target)) = value {
                name(target, &field);
            }
        }
        for (place, target) in snapshot.elements(holder).take(places).enumerate() {
            if let Some(target) = target.filter(|&id| wanted(id)) {
                name(target, &format!("[{place}]"));
            }
        }
    }
}

/// The names under which `holder` references each of `targets`.
fn links(
    snapshot: &impl Snapshot,
    holder: u32,
    targets: &[u32],
    locals: &ThreadLocals,
) -> HashMap<u32, String> {
    let ids = snapshot.object_ids();
    let wanted: HashMap<u64, u32> = targets
        .iter()
        .map(|&number| (ids.0[number as usize], number))
        .collect();
    let mut labels: HashMap<u32, String> = HashMap::new();
    each_reference(
        snapshot,
        holder,
        |id| wanted.contains_key(&id),
        ARRAY_PLACES,
        locals,
        |target, name| {
            let Some(&number) = wanted.get(&target) else {
                return;
            };
            let label = labels.entry(number).or_default();
            if label.ends_with("...") {
                return;
            }
            if !label.is_empty() {
                label.push_str(", ");
            }
            // Only the places of an array are cut; field names are all given.
            let place = name.starts_with('[');
            label.push_str(if place && label.len() > LABEL_CHARS {
                "..."
            } else {
                name
            });
        },
    );
    labels
}

pub(super) fn root_name(kind: &GcRootType) -> &'static str {
    match kind {
        GcRootType::JniGlobal => "JNI global",
        GcRootType::JniLocal { .. } => "JNI local",
        GcRootType::JavaFrame { .. } => "Java frame",
        GcRootType::NativeStack { .. } => "native stack",
        GcRootType::StickyClass => "system class",
        GcRootType::ThreadBlock { .. } => "thread block",
        GcRootType::MonitorUsed => "busy monitor",
        GcRootType::ThreadObject { .. } => "thread",
        GcRootType::Unreachable => "unreachable",
        GcRootType::Unknown(_) => "unknown root",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hprof::test_fixtures::{HeapDumpBuilder, HprofBuilder};

    const TYPE_OBJECT: u8 = 2;

    /// MAT names every field that makes a link, however many, and cuts only
    /// the places of an array.
    #[test]
    fn only_array_places_are_cut() {
        const FIELDS: u64 = 20;
        let names: Vec<String> = (0..FIELDS)
            .map(|i| format!("LONG_FIELD_NAME_{i}"))
            .collect();
        let mut dump = HprofBuilder::new(4);
        dump.add_string(1, "java/lang/Object")
            .add_string(2, "Holder")
            .add_string(3, "[Ljava/lang/Object;")
            .add_load_class(1, 0x108, 0, 1)
            .add_load_class(2, 0x200, 0, 2)
            .add_load_class(3, 0x300, 0, 3);
        for (id, name) in (10..).zip(&names) {
            dump.add_string(id, name);
        }
        let fields: Vec<_> = (10..10 + FIELDS).map(|id| (id, TYPE_OBJECT)).collect();
        let mut heap = HeapDumpBuilder::new(4);
        heap.add_class_dump(0x108, 0, 0, &[])
            .add_class_dump(0x200, 0x108, 4 * FIELDS as u32, &fields)
            .add_class_dump(0x300, 0x108, 0, &[])
            .add_gc_root_sticky_class(0x2000)
            .add_gc_root_sticky_class(0x3000)
            .add_instance_dump(0x1000, 0x108, &[])
            .add_instance_dump(
                0x2000,
                0x200,
                &0x1000u32.to_be_bytes().repeat(FIELDS as usize),
            )
            .add_obj_array_dump(0x3000, 0x300, &[0x1000; 100]);
        dump.add_heap_dump(heap.build());
        let graph = crate::hprof::parse_hprof(&dump.build()).unwrap();
        let number = |id| Snapshot::number_of(&graph, id).unwrap();
        let label = |holder| {
            about(&graph, Some(number(0x1000)), true, &[number(holder)])[0]
                .field
                .clone()
                .unwrap()
        };
        assert_eq!(label(0x2000), format!("{} of", names.join(", ")));
        assert!(label(0x3000).starts_with("[0], [1], "));
        assert!(label(0x3000).ends_with(", ... of"));
    }
}
