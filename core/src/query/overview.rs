//! What the overview says about a heap: its facts and its biggest objects.
//! See docs/parity/specs/P2-07-overview.md.

use std::collections::HashSet;

use crate::analysis::string_analysis::extract_string_value;
use crate::graph::{DominatorTree, VIRTUAL_ROOT_ID};
use crate::hprof::{ClassId, FieldValue, GcRootType, ObjectId};
use crate::operation::{walk, OperationPhase};
use crate::snapshot::Snapshot;

use super::CellValue;

pub(super) const NOT_AVAILABLE: &str = "not available";

/// The cells of the one row of `heap_dump_overview`, in its columns' order.
pub(super) fn facts(snapshot: &impl Snapshot) -> Vec<CellValue> {
    let int = |value: u64| CellValue::Int(value as i64);
    let text =
        |value: Option<String>| CellValue::Str(value.unwrap_or_else(|| NOT_AVAILABLE.to_string()));
    let classes = snapshot
        .classes()
        .filter(|class| snapshot.number_of(class.class_obj_id).is_some())
        .count();
    let unreachable = snapshot.unreachable();
    let kept = snapshot
        .gc_roots()
        .iter()
        .any(|root| matches!(root.root_type, GcRootType::Unreachable));
    let roots: HashSet<ObjectId> = snapshot.root_object_ids().collect();
    let identifier = snapshot.identifier_size();
    let compressed = (identifier == 8).then(|| {
        let compressed = snapshot.reference_size() == 4;
        (if compressed { "yes" } else { "no" }).to_string()
    });
    vec![
        int(snapshot.total_shallow_size()),
        int(snapshot.object_count() as u64),
        int(classes as u64),
        int(class_loaders(snapshot)),
        int(roots.len() as u64),
        int(unreachable.total_count),
        int(unreachable.total_shallow_size),
        CellValue::Str((if kept { "kept" } else { "removed" }).to_string()),
        text(jvm_version(snapshot)),
        text(snapshot.taken_millis().map(utc)),
        CellValue::Str(format!("{}-bit", u32::from(identifier) * 8)),
        text(compressed),
        snapshot.heap_note().map_or(CellValue::Null, CellValue::Str),
    ]
}

/// The classes that extend the class of this name, itself included.
fn subclasses(snapshot: &impl Snapshot, name: &str) -> HashSet<ClassId> {
    snapshot
        .classes()
        .filter(|class| {
            let mut next = Some(*class);
            // A damaged dump can name a class as its own ancestor.
            for _ in 0..1000 {
                match next {
                    Some(at) if at.name.as_deref() == Some(name) => return true,
                    Some(at) => next = snapshot.class(at.super_class_id),
                    None => break,
                }
            }
            false
        })
        .map(|class| class.class_obj_id)
        .collect()
}

/// The class loader objects; the bootstrap loader is one of them, at address 0.
fn class_loaders(snapshot: &impl Snapshot) -> u64 {
    let loaders = subclasses(snapshot, "java.lang.ClassLoader");
    let count = snapshot.object_ids().0.len() as u32;
    let found = walk(OperationPhase::Analyzing, "objects", 0..count)
        .filter(|&number| loaders.contains(&snapshot.class_of(number)))
        .count();
    found as u64
}

/// `java.version` of the system properties, the first `java.util.Properties`
/// that says it, or `java.specification.version` where that has no text, as in
/// some 32-bit dumps. `None` if neither can be read from the dump.
fn jvm_version(snapshot: &impl Snapshot) -> Option<String> {
    if !snapshot.values_available() {
        return None;
    }
    let properties = subclasses(snapshot, "java.util.Properties");
    let count = snapshot.object_ids().0.len() as u32;
    let ids = snapshot.object_ids().0;
    let found: Vec<ObjectId> = (0..count)
        .filter(|&number| properties.contains(&snapshot.class_of(number)))
        .map(|number| ids[number as usize])
        .collect();
    ["java.version", "java.specification.version"]
        .into_iter()
        .find_map(|key| found.iter().find_map(|&map| map_value(snapshot, map, key)))
}

fn reference(snapshot: &impl Snapshot, id: ObjectId, field: &str) -> Option<ObjectId> {
    match snapshot.field(snapshot.object(id)?, field)? {
        FieldValue::ObjectRef(to) => to,
        _ => None,
    }
}

/// The text under `key` in a `Properties`: its `map` since Java 9, its own
/// `table` before.
fn map_value(snapshot: &impl Snapshot, map: ObjectId, key: &str) -> Option<String> {
    let table = reference(snapshot, map, "map")
        .and_then(|inner| reference(snapshot, inner, "table"))
        .or_else(|| reference(snapshot, map, "table"))?;
    // A chain is followed by `next`; a damaged one may go round.
    let mut seen = HashSet::new();
    for slot in snapshot.outbounds(table) {
        let mut entry = Some(slot);
        while let Some(id) = entry.filter(|&id| seen.insert(id)) {
            // A `ConcurrentHashMap` calls the value `val`, and a bin that is
            // a tree holds its entries as `first`.
            let name = reference(snapshot, id, "key")
                .and_then(|name| extract_string_value(snapshot, name));
            if name.as_deref() == Some(key) {
                let value =
                    reference(snapshot, id, "val").or_else(|| reference(snapshot, id, "value"))?;
                return extract_string_value(snapshot, value);
            }
            entry = reference(snapshot, id, "next").or_else(|| reference(snapshot, id, "first"));
        }
    }
    None
}

/// `2026-12-31 10:04:52 UTC`.
fn utc(millis: u64) -> String {
    let seconds = millis / 1000;
    let (days, time) = (seconds / 86_400, seconds % 86_400);
    // Days since 1970-01-01 to a date, counting years from 1 March.
    let days = days + 719_468;
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}

/// The biggest objects, as (object, retained bytes), and the heap's bytes: the
/// top of the dominator tree, largest first, while fewer than 3 are taken, or
/// they hold under a quarter of the heap and are fewer than 10; none after one
/// smaller than 1% of the heap.
pub(super) fn biggest(dominator: &DominatorTree) -> (Vec<(ObjectId, u64)>, u64) {
    let mut top: Vec<(ObjectId, u64)> = dominator
        .dominated_by(VIRTUAL_ROOT_ID)
        .map(|id| (id, dominator.retained_size(id)))
        .collect();
    top.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let heap: u64 = top.iter().map(|&(_, retained)| retained).sum();
    let (mut taken, mut sum) = (0, 0);
    for &(_, retained) in &top {
        if taken >= 3 && (taken >= 10 || sum >= heap / 4) {
            break;
        }
        taken += 1;
        sum += retained;
        if retained < heap / 100 {
            break;
        }
    }
    top.truncate(taken);
    (top, heap)
}

#[cfg(test)]
mod tests {
    use super::utc;

    #[test]
    fn a_time_is_a_date_in_utc() {
        assert_eq!(utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc(951_827_696_000), "2000-02-29 12:34:56 UTC");
        assert_eq!(utc(1_798_761_599_999), "2026-12-31 23:59:59 UTC");
    }
}
