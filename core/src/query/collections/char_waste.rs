//! `waste_in_char_arrays`: `char[]` much longer than the strings that use them,
//! which `substring` made on Java before 7u6.
//! See docs/parity/specs/P4-18-char-waste.md.

use crate::hprof::{field_types, FieldValue, ObjectKind};
use crate::operation::{walk, OperationPhase};
use crate::snapshot::Snapshot;

const STRING: &str = "java.lang.String";

/// The numbers of the `char[]` of which at least `minimum` characters are used
/// by no string, in object order.
pub(in crate::query) fn wasting_arrays(
    snapshot: &impl Snapshot,
    minimum: u64,
) -> Result<Vec<u32>, String> {
    if !snapshot.values_available() {
        return Err(
            "not available: the dump cannot be read, so what strings use is unknown".into(),
        );
    }
    let ids = &snapshot.object_ids().0;
    let mut found = Vec::new();
    for number in walk(OperationPhase::Analyzing, "objects", 0..ids.len() as u32) {
        if snapshot.class_name(snapshot.class_of(number)) != Some("char[]") {
            continue;
        }
        let Some(ObjectKind::PrimitiveArray { length, .. }) = snapshot
            .object(ids[number as usize])
            .map(|object| object.kind)
        else {
            continue;
        };
        let length = u64::from(length);
        if length >= minimum && wastes(snapshot, number, length, minimum)? {
            found.push(number);
        }
    }
    // Such a dump can still hold a long char[] that nothing uses at all.
    if found.is_empty() && !any_string_holds_chars(snapshot) {
        return Err(
            "not available: no String of this dump holds a char[] (Strings of Java 9 \
             and later hold byte[], which they do not share)"
                .into(),
        );
    }
    Ok(found)
}

/// Whether this is a dump of a Java whose strings can share a `char[]`.
fn any_string_holds_chars(snapshot: &impl Snapshot) -> bool {
    let ids = &snapshot.object_ids().0;
    (0..ids.len() as u32)
        .filter(|&number| snapshot.class_name(snapshot.class_of(number)) == Some(STRING))
        // The first string that holds an array tells it for all of them.
        .find_map(|number| {
            let string = snapshot.object(ids[number as usize])?;
            let FieldValue::ObjectRef(Some(to)) = snapshot.field(string, "value")? else {
                return None;
            };
            match snapshot.object(to)?.kind {
                ObjectKind::PrimitiveArray { element_type, .. } => {
                    Some(element_type == field_types::CHAR)
                }
                _ => None,
            }
        })
        .unwrap_or(false)
}

/// Whether the array at `number` is to be reported.
fn wastes(
    snapshot: &impl Snapshot,
    number: u32,
    length: u64,
    minimum: u64,
) -> Result<bool, String> {
    let ids = &snapshot.object_ids().0;
    // The part of the array each string uses.
    let mut used = Vec::new();
    for referrer in snapshot.incoming_numbers(number) {
        if snapshot.class_name(snapshot.class_of(referrer)) != Some(STRING) {
            return Ok(false);
        }
        let Some(string) = snapshot.object(ids[referrer as usize]) else {
            return Err("not available: a String of this dump cannot be read".into());
        };
        let int = |name| match snapshot.field(string, name) {
            Some(FieldValue::Int(value)) => Some(u64::try_from(value).unwrap_or(0)),
            _ => None,
        };
        let offset = int("offset").unwrap_or(0).min(length);
        let count = int("count").unwrap_or(length - offset);
        if length.saturating_sub(count) < minimum {
            return Ok(false);
        }
        used.push((offset, offset.saturating_add(count).min(length)));
    }
    Ok(match used.len() {
        0 => length > minimum,
        1 => true,
        _ => length - covered(used) > minimum,
    })
}

/// How many places the ranges cover together.
fn covered(mut ranges: Vec<(u64, u64)>) -> u64 {
    ranges.sort_unstable();
    let (mut total, mut end) = (0, 0);
    for (from, to) in ranges {
        total += to.saturating_sub(from.max(end));
        end = end.max(to);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_and_nested_ranges_count_once() {
        assert_eq!(covered(vec![(5, 20), (0, 10)]), 20);
        assert_eq!(covered(vec![(0, 30), (5, 10)]), 30);
        assert_eq!(covered(vec![(0, 25), (25, 49)]), 49);
        assert_eq!(covered(vec![(75, 100), (0, 25)]), 50);
    }
}
