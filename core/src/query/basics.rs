//! What a dump holds besides its live objects, and what its JVM was told:
//! `unreachable_objects` and `system_properties`.
//! See docs/parity/specs/P3-09-unreachable.md and P3-10-system-properties.md.

use std::collections::HashSet;

use crate::analysis::string_analysis::{extract_string_value, TEXT_CLASSES};
use crate::hprof::{FieldValue, GcRootType, ObjectId};
use crate::snapshot::Snapshot;

use super::overview::{subclasses, NOT_AVAILABLE};
use super::registry::{Row, RowOf};
use super::CellValue;

/// One row per class of the objects that were dropped because no GC root
/// reaches them, largest shallow size first.
pub(super) fn unreachable_objects(snapshot: &impl Snapshot) -> Result<Vec<Row>, String> {
    let kept = snapshot
        .gc_roots()
        .iter()
        .any(|root| matches!(root.root_type, GcRootType::Unreachable));
    if kept {
        return Err("no unreachable objects removed (kept)".to_string());
    }
    Ok(snapshot
        .unreachable()
        .by_class
        .iter()
        .map(|entry| {
            let cells = vec![
                CellValue::Str(entry.class_name.clone()),
                CellValue::Int(entry.count as i64),
                CellValue::Int(entry.shallow_size as i64),
            ];
            // The row stands for the class, if it is still in the dump: never
            // for its instances, as those listed here are gone.
            Row::new(cells, RowOf::Value(snapshot.number_of(entry.class_id)))
        })
        .collect())
}

/// One row per entry of `java.lang.System`'s properties, in table order.
pub(super) fn system_properties(snapshot: &impl Snapshot) -> Result<Vec<Row>, String> {
    let missing =
        |what: &str| format!("system properties are {NOT_AVAILABLE}: the dump holds no {what}");
    if !snapshot.values_available() {
        return Err(missing("field values"));
    }
    let system = snapshot
        .classes()
        .find(|class| {
            class.class_loader_id == 0 && class.name.as_deref() == Some("java.lang.System")
        })
        .ok_or_else(|| missing("java.lang.System"))?;
    let statics = snapshot.statics(system.class_obj_id);
    let properties = ["props", "systemProperties"]
        .iter()
        .find_map(
            |&name| match statics.iter().find(|(field, _)| field == name) {
                Some((_, FieldValue::ObjectRef(Some(to)))) => Some(*to),
                _ => None,
            },
        )
        .ok_or_else(|| missing("properties in java.lang.System"))?;
    let collection = labelled(snapshot, properties).ok_or_else(|| missing("properties object"))?;
    let entries = entries(snapshot, properties).ok_or_else(|| missing("table of properties"))?;
    Ok(entries
        .into_iter()
        .map(|(key, value)| {
            let text = |id: Option<ObjectId>| match id {
                None => CellValue::Null,
                Some(id) => CellValue::Str(shown(snapshot, id)),
            };
            let cells = vec![CellValue::Str(collection.clone()), text(key), text(value)];
            let subject = value.or(key).and_then(|id| snapshot.number_of(id));
            Row::new(cells, RowOf::Value(subject))
        })
        .collect())
}

/// `class @ address`.
fn labelled(snapshot: &impl Snapshot, id: ObjectId) -> Option<String> {
    let number = snapshot.number_of(id)?;
    let class = snapshot.class_name(snapshot.class_of(number));
    Some(format!("{} @ 0x{id:08X}", class.unwrap_or("<unknown>")))
}

/// The text of a string, or what other objects are called.
fn shown(snapshot: &impl Snapshot, id: ObjectId) -> String {
    if let Some(text) = extract_string_value(snapshot, id) {
        return text;
    }
    let string = snapshot.object(id).is_some_and(|object| {
        snapshot
            .class_name(object.class_id())
            .is_some_and(|name| TEXT_CLASSES.contains(&name))
    });
    match labelled(snapshot, id) {
        Some(label) if !string => label,
        _ => NOT_AVAILABLE.to_string(),
    }
}

fn reference(snapshot: &impl Snapshot, id: ObjectId, field: &str) -> Option<ObjectId> {
    match snapshot.field(snapshot.object(id)?, field)? {
        FieldValue::ObjectRef(to) => to,
        _ => None,
    }
}

/// The key and value of one entry of a map, each of which a damaged dump may
/// lack.
type Entry = (Option<ObjectId>, Option<ObjectId>);

/// The entries of a `Properties`, bucket by bucket and down each chain: of its
/// `map` since Java 9, of its own `table` before. `None` if it has no table.
fn entries(snapshot: &impl Snapshot, map: ObjectId) -> Option<Vec<Entry>> {
    let table = reference(snapshot, map, "map")
        .and_then(|inner| reference(snapshot, inner, "table"))
        .or_else(|| reference(snapshot, map, "table"))?;
    let table = snapshot.number_of(table)?;
    let mut found = Vec::new();
    // A damaged chain may go round.
    let mut seen = HashSet::new();
    for slot in snapshot.elements(table) {
        let mut entry = slot;
        while let Some(id) = entry.filter(|&id| seen.insert(id)) {
            // A bin that is a tree has no key: its entries hang from `first`.
            // A `ConcurrentHashMap` calls the value `val` and holds no null,
            // so its nodes without a key are no entries.
            let field = |name| snapshot.field(snapshot.object(id)?, name);
            let object = |value| match value {
                FieldValue::ObjectRef(to) => to,
                _ => None,
            };
            if let Some(key) = field("key").map(object) {
                match field("val") {
                    Some(value) if key.is_some() => found.push((key, object(value))),
                    Some(_) => {}
                    None => found.push((key, field("value").and_then(object))),
                }
            }
            entry = reference(snapshot, id, "next").or_else(|| reference(snapshot, id, "first"));
        }
    }
    Some(found)
}

/// The text under `key` in the first `java.util.Properties` that has it.
pub(super) fn property_anywhere(snapshot: &impl Snapshot, keys: &[&str]) -> Option<String> {
    if !snapshot.values_available() {
        return None;
    }
    let classes = subclasses(snapshot, "java.util.Properties");
    let ids = snapshot.object_ids().0;
    let found: Vec<_> = (0..ids.len() as u32)
        .filter(|&number| classes.contains(&snapshot.class_of(number)))
        .filter_map(|number| entries(snapshot, ids[number as usize]))
        .collect();
    keys.iter().find_map(|&wanted| {
        found.iter().find_map(|entries| {
            entries.iter().find_map(|&(key, value)| {
                (extract_string_value(snapshot, key?).as_deref() == Some(wanted))
                    .then(|| extract_string_value(snapshot, value?))
                    .flatten()
            })
        })
    })
}
