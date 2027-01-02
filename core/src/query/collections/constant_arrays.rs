//! `primitive_arrays_with_a_constant_value`: the primitive arrays that hold one
//! value only, which are mostly buffers nobody filled.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use super::{int, retained, row, Group};
use crate::graph::DominatorTree;
use crate::hprof::{field_types, ObjectKind};
use crate::operation::{walk, OperationPhase};
use crate::query::registry::Row;
use crate::query::{CellValue, ObjectSet};
use crate::snapshot::Snapshot;

/// The arrays of more than one element whose elements all have the same bits,
/// grouped by class, length and value, largest shallow size first.
pub(in crate::query) fn constant_arrays(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: Option<&ObjectSet>,
) -> Result<Vec<Row>, String> {
    if !snapshot.values_available() {
        return Err(
            "not available: the dump cannot be read, so what arrays hold is unknown".into(),
        );
    }
    // Class name, element type, length and the bits of the value.
    let mut groups: BTreeMap<(String, u8, u32, u64), Group> = BTreeMap::new();
    let ids = &snapshot.object_ids().0;
    let count = set.map_or(ids.len() as u32, |set| set.numbers().len() as u32);
    for at in walk(OperationPhase::Analyzing, "objects", 0..count) {
        let number = set.map_or(at, |set| set.numbers()[at as usize]);
        let Some(object) = snapshot.object(ids[number as usize]) else {
            continue;
        };
        let ObjectKind::PrimitiveArray {
            element_type,
            length,
        } = object.kind
        else {
            continue;
        };
        if length < 2 {
            continue;
        }
        let Some((name, width)) = element(element_type) else {
            continue;
        };
        let data = object.field_data();
        if data.len() != length as usize * width {
            return Err(format!(
                "not available: the content of an array of {length} {name} cannot be read"
            ));
        }
        // Each element is the one before it.
        if data[width..] != data[..data.len() - width] {
            continue;
        }
        let bits = data[..width]
            .iter()
            .fold(0, |bits, &byte| bits << 8 | u64::from(byte));
        let class = snapshot
            .class_name(snapshot.class_of(number))
            .map_or_else(|| format!("{name}[]"), str::to_string);
        groups
            .entry((class, element_type, length, bits))
            .or_default()
            .add(snapshot, number);
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    // Stable, so groups of one shallow size stay by class, length and value.
    groups.sort_by_key(|(_, group)| Reverse(group.shallow));
    let all: Vec<&Group> = groups.iter().map(|(_, group)| group).collect();
    let sizes = retained(snapshot, dominator, &all);
    Ok(groups
        .into_iter()
        .zip(sizes)
        .map(|(((class, element_type, length, bits), group), retained)| {
            let value = value_text(element_type, bits);
            let what = format!("{class} of length {length} filled with {value}");
            let cells = vec![
                CellValue::Str(class),
                int(u64::from(length)),
                CellValue::Str(value),
                int(group.numbers.len() as u64),
                int(group.shallow),
                int(retained),
            ];
            row(cells, what, group.numbers)
        })
        .collect())
}

/// The Java name of an element type and the bytes of one element.
fn element(element_type: u8) -> Option<(&'static str, usize)> {
    Some(match element_type {
        field_types::BOOLEAN => ("boolean", 1),
        field_types::CHAR => ("char", 2),
        field_types::FLOAT => ("float", 4),
        field_types::DOUBLE => ("double", 8),
        field_types::BYTE => ("byte", 1),
        field_types::SHORT => ("short", 2),
        field_types::INT => ("int", 4),
        field_types::LONG => ("long", 8),
        _ => return None,
    })
}

/// The value with these bits, as Java would write it.
fn value_text(element_type: u8, bits: u64) -> String {
    match element_type {
        field_types::BOOLEAN => (bits != 0).to_string(),
        field_types::CHAR => match char::from_u32(bits as u32) {
            Some(c) if c == ' ' || !c.is_control() && !c.is_whitespace() => c.to_string(),
            _ => format!("\\u{bits:04x}"),
        },
        field_types::FLOAT => f32::from_bits(bits as u32).to_string(),
        field_types::DOUBLE => f64::from_bits(bits).to_string(),
        field_types::BYTE => (bits as u8 as i8).to_string(),
        field_types::SHORT => (bits as u16 as i16).to_string(),
        field_types::INT => (bits as u32 as i32).to_string(),
        _ => (bits as i64).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_written_by_their_type() {
        assert_eq!(value_text(field_types::BYTE, 0xff), "-1");
        assert_eq!(value_text(field_types::SHORT, 0x8000), "-32768");
        assert_eq!(value_text(field_types::INT, 0xffff_fffe), "-2");
        assert_eq!(value_text(field_types::LONG, u64::MAX), "-1");
        assert_eq!(value_text(field_types::BOOLEAN, 1), "true");
        assert_eq!(value_text(field_types::CHAR, 0x41), "A");
        assert_eq!(value_text(field_types::CHAR, 0x20), " ");
        assert_eq!(value_text(field_types::CHAR, 0), "\\u0000");
        assert_eq!(value_text(field_types::CHAR, 0xd800), "\\ud800");
        assert_eq!(
            value_text(field_types::FLOAT, u64::from(1.5f32.to_bits())),
            "1.5"
        );
    }
}
