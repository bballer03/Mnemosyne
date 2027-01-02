//! `find_strings` and `group_by_value`: objects by what they say.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use regex::Regex;

use super::{int, retained, row, Group};
use crate::graph::DominatorTree;
use crate::hprof::{FieldValue, ObjectKind};
use crate::operation::{walk, OperationPhase};
use crate::query::names::{object_name, value_text};
use crate::query::overview::subclasses;
use crate::query::registry::{Row, RowOf};
use crate::query::{CellValue, ObjectSet};
use crate::snapshot::Snapshot;

const STRING: &str = "java.lang.String";

/// The objects whose text `pattern` matches as a whole, in object order: of
/// `set`, or else every string of the heap.
pub(in crate::query) fn find_strings(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: Option<&ObjectSet>,
    pattern: &str,
) -> Result<Vec<Row>, String> {
    readable(snapshot)?;
    // The pattern alone first, so that the error is about what was written.
    Regex::new(pattern).map_err(|error| {
        format!("'{pattern}' is not a pattern (back-references and look-around are not supported): {error}")
    })?;
    // A dot matches line breaks too, as it does in MAT.
    let whole =
        Regex::new(&format!(r"(?s)\A(?:{pattern})\z")).map_err(|error| error.to_string())?;
    let ids = &snapshot.object_ids().0;
    let mut numbers = match set {
        Some(set) => set.numbers().to_vec(),
        None => {
            let strings: Vec<u32> = (0..ids.len() as u32)
                .filter(|&number| snapshot.class_name(snapshot.class_of(number)) == Some(STRING))
                .collect();
            strings
        }
    };
    numbers.sort_unstable();
    numbers.dedup();
    let loaders = subclasses(snapshot, "java.lang.ClassLoader");
    let mut rows = Vec::new();
    let count = numbers.len() as u32;
    for at in walk(OperationPhase::Analyzing, "objects", 0..count) {
        let number = numbers[at as usize];
        let id = ids[number as usize];
        // Arrays and class loaders have no text to search, nor have classes,
        // which are not objects here.
        let Some(object) = snapshot.object(id) else {
            continue;
        };
        if !matches!(object.kind, ObjectKind::Instance) || loaders.contains(&object.class_id()) {
            continue;
        }
        let Some(text) = object_name(snapshot, id).filter(|text| whole.is_match(text)) else {
            continue;
        };
        let class = snapshot
            .class_name(object.class_id())
            .unwrap_or_default()
            .to_string();
        rows.push(Row::new(
            vec![
                CellValue::Id(id),
                CellValue::Str(class),
                CellValue::Str(text),
                int(snapshot.shallow_size(number)),
                int(dominator.retained_size(id)),
            ],
            RowOf::Object(number),
        ));
    }
    Ok(rows)
}

/// The objects grouped by their text, or by what the field path `field` holds,
/// largest shallow size first. The objects that have no such value are one
/// group of their own.
pub(in crate::query) fn group_by_value(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: &ObjectSet,
    field: Option<&str>,
) -> Result<Vec<Row>, String> {
    readable(snapshot)?;
    let path: Vec<&str> = field.map_or_else(Vec::new, |field| field.split('.').collect());
    let ids = &snapshot.object_ids().0;
    let mut groups: BTreeMap<Option<String>, (Group, u64)> = BTreeMap::new();
    let count = set.numbers().len() as u32;
    for at in walk(OperationPhase::Analyzing, "objects", 0..count) {
        let number = set.numbers()[at as usize];
        let id = ids[number as usize];
        let value = match field {
            Some(field) => field_value(snapshot, id, &path)
                .map_err(|stop| format!("-field {field}: {stop} is not a reference"))?,
            None => object_name(snapshot, id),
        };
        let (group, own) = groups.entry(value).or_default();
        group.add(snapshot, number);
        *own += dominator.retained_size(id);
    }
    let mut groups: Vec<(Option<String>, (Group, u64))> = groups.into_iter().collect();
    // Of one shallow size, by value as Java orders texts.
    groups.sort_by_cached_key(|(value, (group, _))| {
        let order: Option<Vec<u16>> = value.as_ref().map(|v| v.encode_utf16().collect());
        (Reverse(group.shallow), order)
    });
    let all: Vec<&Group> = groups.iter().map(|(_, (group, _))| group).collect();
    let sizes = retained(snapshot, dominator, &all);
    Ok(groups
        .into_iter()
        .zip(sizes)
        .map(|((value, (group, own)), retained)| {
            let what = match &value {
                Some(value) => format!("objects with the value {value:?}"),
                None => "objects without a value".to_string(),
            };
            let objects = group.numbers.len() as u64;
            let cells = vec![
                value.map_or(CellValue::Null, CellValue::Str),
                int(objects),
                int(group.shallow),
                int(own / objects),
                int(retained),
            ];
            row(cells, what, group.numbers)
        })
        .collect())
}

/// What the field path holds: a number as itself, an object as its text. `None`
/// if the path leads nowhere or to an object without text. A path that goes on
/// through a number is an error that names that field.
fn field_value(
    snapshot: &impl Snapshot,
    mut id: u64,
    path: &[&str],
) -> Result<Option<String>, String> {
    let Some((last, through)) = path.split_last() else {
        return Ok(None);
    };
    let field = |id: u64, name: &str| {
        let fields = snapshot.fields(snapshot.object(id)?);
        let (_, value) = fields.into_iter().find(|(field, _)| field == name)?;
        Some(value)
    };
    for &name in through {
        match field(id, name) {
            Some(FieldValue::ObjectRef(Some(to))) => id = to,
            Some(FieldValue::ObjectRef(None)) | None => return Ok(None),
            Some(_) => return Err(name.to_string()),
        }
    }
    Ok(match field(id, last) {
        Some(FieldValue::ObjectRef(to)) => to.and_then(|to| object_name(snapshot, to)),
        value => value.as_ref().and_then(value_text),
    })
}

fn readable(snapshot: &impl Snapshot) -> Result<(), String> {
    if snapshot.values_available() {
        Ok(())
    } else {
        Err("not available: the dump cannot be read, so what objects say is unknown".into())
    }
}
