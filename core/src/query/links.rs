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
const ARRAY_PLACES: usize = 1 << 20;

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
    match parent {
        Some(parent) if !inbound => {
            // One pass over the parent serves every row.
            fields = links(snapshot, parent, rows);
        }
        Some(parent) => {
            for &row in rows {
                fields.extend(
                    links(snapshot, row, &[parent])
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

/// The names under which `holder` references each of `targets`.
fn links(snapshot: &impl Snapshot, holder: u32, targets: &[u32]) -> HashMap<u32, String> {
    let ids = snapshot.object_ids();
    let wanted: HashMap<u64, u32> = targets
        .iter()
        .map(|&number| (ids.0[number as usize], number))
        .collect();
    let mut labels: HashMap<u32, String> = HashMap::new();
    let mut name = |target: Option<u64>, name: &str| {
        let Some(&number) = target.and_then(|id| wanted.get(&id)) else {
            return;
        };
        let label = labels.entry(number).or_default();
        if label.ends_with("...") {
            return;
        }
        if !label.is_empty() {
            label.push_str(", ");
        }
        label.push_str(if label.len() > LABEL_CHARS {
            "..."
        } else {
            name
        });
    };

    let id = ids.0[holder as usize];
    // The class of an object is its first reference.
    let class_of = snapshot.class_of(holder);
    name(snapshot.number_of(class_of).map(|_| class_of), "<class>");
    if let Some(class) = snapshot.class(id) {
        name(Some(class.super_class_id), "<super>");
        name(Some(class.class_loader_id), "<classloader>");
        for (field, value) in snapshot.statics(class.class_obj_id) {
            if let &FieldValue::ObjectRef(target) = value {
                name(target, field);
            }
        }
    } else if let Some(object) = snapshot.object(id) {
        for (field, value) in snapshot.fields(object) {
            if let FieldValue::ObjectRef(target) = value {
                name(target, &field);
            }
        }
        for (place, target) in snapshot.elements(holder).take(ARRAY_PLACES).enumerate() {
            if target.is_some_and(|id| wanted.contains_key(&id)) {
                name(target, &format!("[{place}]"));
            }
        }
    }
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
