use crate::analysis::smallest;
use crate::graph::DominatorTree;
use crate::hprof::{field_types, FieldValue, ObjectId, ObjectKind};
use crate::operation::until_stopped;
use crate::snapshot::{Object, Snapshot};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StringInfo {
    pub object_id: ObjectId,
    pub value: String,
    pub byte_length: u64,
    pub retained_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateStringGroup {
    pub value: String,
    pub count: usize,
    pub total_wasted_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StringReport {
    pub total_strings: usize,
    pub total_string_bytes: u64,
    pub unique_strings: usize,
    pub duplicate_groups: Vec<DuplicateStringGroup>,
    pub total_duplicate_waste: u64,
    pub top_strings_by_size: Vec<StringInfo>,
}

pub fn analyze_strings(
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
    top_n: usize,
    min_duplicate_count: usize,
) -> StringReport {
    let mut total_strings = 0;
    let mut total_string_bytes = 0;
    // Each text once, with how often it is there and its largest length.
    let mut grouped: HashMap<Box<str>, (usize, u64)> = HashMap::new();

    let strings = until_stopped(graph.objects()).filter_map(|object| {
        if graph.class_name(object.class_id()) != Some("java.lang.String") {
            return None;
        }
        let (value, byte_length) = decode_string_object(graph, object)?;
        total_strings += 1;
        total_string_bytes += byte_length;
        match grouped.get_mut(value.as_str()) {
            Some(entry) => {
                entry.0 += 1;
                entry.1 = entry.1.max(byte_length);
            }
            None => {
                grouped.insert(value.as_str().into(), (1, byte_length));
            }
        }
        Some((Reverse(byte_length), object.id(), value))
    });
    // Longest first, then by address.
    let top_strings_by_size = smallest(top_n, strings)
        .into_iter()
        .map(|(Reverse(byte_length), object_id, value)| StringInfo {
            object_id,
            value,
            byte_length,
            retained_bytes: dominator.map(|dom| dom.retained_size(object_id)),
        })
        .collect();

    let unique_strings = grouped.len();
    let mut duplicate_groups: Vec<DuplicateStringGroup> = grouped
        .into_iter()
        .filter_map(|(value, (count, byte_length))| {
            if count < min_duplicate_count {
                return None;
            }

            Some(DuplicateStringGroup {
                value: value.into(),
                count,
                total_wasted_bytes: (count.saturating_sub(1) as u64) * byte_length,
            })
        })
        .collect();

    duplicate_groups.sort_by(|left, right| {
        right
            .total_wasted_bytes
            .cmp(&left.total_wasted_bytes)
            .then_with(|| right.count.cmp(&left.count))
            .then_with(|| left.value.cmp(&right.value))
    });

    let total_duplicate_waste = duplicate_groups
        .iter()
        .map(|group| group.total_wasted_bytes)
        .sum();

    StringReport {
        total_strings,
        total_string_bytes,
        unique_strings,
        duplicate_groups,
        total_duplicate_waste,
        top_strings_by_size,
    }
}

/// The classes that keep their text in a `value` array. Any other class may use
/// that name for an array that is not text.
pub(crate) const TEXT_CLASSES: [&str; 3] = [
    "java.lang.String",
    "java.lang.StringBuilder",
    "java.lang.StringBuffer",
];

/// The text of a `char[]`. As in MAT, it is empty where the first 1024
/// characters are all zero.
pub(crate) fn char_array_text(graph: &impl Snapshot, array_id: ObjectId) -> Option<String> {
    let object = graph.object(array_id)?;
    let ObjectKind::PrimitiveArray {
        element_type: field_types::CHAR,
        length,
    } = object.kind()
    else {
        return None;
    };
    // No data for an array that has elements means it was not retained.
    if object.field_data().is_empty() && length != 0 {
        return None;
    }
    let units = utf16_units(object.field_data(), true);
    if units.iter().take(1024).all(|&unit| unit == 0) {
        return Some(String::new());
    }
    Some(String::from_utf16_lossy(&units))
}

pub(crate) fn extract_string_value(graph: &impl Snapshot, string_id: ObjectId) -> Option<String> {
    let object = graph.object(string_id)?;
    let (value, _) = decode_string_object(graph, object)?;
    Some(value)
}

fn decode_string_object(graph: &impl Snapshot, object: Object<'_>) -> Option<(String, u64)> {
    if !TEXT_CLASSES.contains(&graph.class_name(object.class_id())?) {
        return None;
    }
    let field = |name| graph.field(object, name);
    let value_ref = match field("value")? {
        FieldValue::ObjectRef(Some(array_id)) => array_id,
        _ => return None,
    };
    let array_object = graph.object(value_ref)?;
    let ObjectKind::PrimitiveArray {
        element_type,
        length,
    } = array_object.kind()
    else {
        return None;
    };
    // No data for an array that has elements means it was not retained.
    if array_object.field_data().is_empty() && length != 0 {
        return None;
    }

    let coder = match field("coder") {
        Some(FieldValue::Byte(value)) => Some(value),
        Some(FieldValue::Int(value)) => i8::try_from(value).ok(),
        _ => None,
    };
    let data = &array_object.field_data();
    let units: Vec<u16> = match element_type {
        field_types::CHAR => utf16_units(data, true),
        field_types::BYTE if coder == Some(1) => utf16_units(data, graph.utf16_big_endian()),
        // Latin-1: one byte per character.
        field_types::BYTE => data.iter().map(|&byte| u16::from(byte)).collect(),
        _ => return None,
    };

    // Before JDK 7u6 strings could share an array and name their part of it.
    let units = match field("count") {
        Some(FieldValue::Int(count)) => {
            let offset = match field("offset") {
                Some(FieldValue::Int(offset)) => offset,
                _ => 0,
            };
            let rest = units.get(usize::try_from(offset).ok()?..)?;
            &rest[..rest.len().min(usize::try_from(count).ok()?)]
        }
        _ => &units[..],
    };

    Some((String::from_utf16_lossy(units), units.len() as u64))
}

// `as_chunks` is unstable on our pinned MSRV toolchain; suppress the newer
// clippy lint (only fires on toolchains where it's stabilized) rather than
// adopting an API not available everywhere this crate builds.
#[allow(unknown_lints, clippy::chunks_exact_to_as_chunks)]
fn utf16_units(bytes: &[u8], big_endian: bool) -> Vec<u16> {
    let unit = if big_endian {
        u16::from_be_bytes
    } else {
        u16::from_le_bytes
    };
    bytes
        .chunks_exact(2)
        .map(|chunk| unit([chunk[0], chunk[1]]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hprof::{
        field_types, ClassInfo, FieldDescriptor, HeapObject, ObjectGraph, ObjectKind,
    };

    fn add_class(
        graph: &mut ObjectGraph,
        class_id: ObjectId,
        super_class_id: ObjectId,
        name: &str,
        fields: Vec<FieldDescriptor>,
    ) {
        graph.classes.insert(
            class_id,
            ClassInfo {
                class_obj_id: class_id,
                super_class_id,
                class_loader_id: 0,
                instance_size: 0,
                name: Some(name.into()),
                instance_fields: fields,
                static_references: Vec::new(),
            },
        );
    }

    fn object_ref_bytes(id: u64) -> Vec<u8> {
        id.to_be_bytes().to_vec()
    }

    fn string_field_bytes(value_array_id: u64, coder: i8) -> Vec<u8> {
        let mut bytes = object_ref_bytes(value_array_id);
        bytes.push(coder as u8);
        bytes
    }

    fn make_graph() -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 1, 0, "java.lang.Object", Vec::new());
        add_class(
            &mut graph,
            2,
            1,
            "java.lang.String",
            vec![
                FieldDescriptor {
                    name: Some("value".into()),
                    field_type: field_types::OBJECT,
                },
                FieldDescriptor {
                    name: Some("coder".into()),
                    field_type: field_types::BYTE,
                },
            ],
        );

        graph.objects.insert(
            10,
            HeapObject {
                id: 10,
                class_id: 2,
                shallow_size: 24,
                references: vec![100],
                field_data: string_field_bytes(100, 1),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            11,
            HeapObject {
                id: 11,
                class_id: 2,
                shallow_size: 24,
                references: vec![101],
                field_data: string_field_bytes(101, 1),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            12,
            HeapObject {
                id: 12,
                class_id: 2,
                shallow_size: 24,
                references: vec![102],
                field_data: string_field_bytes(102, 0),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            13,
            HeapObject {
                id: 13,
                class_id: 2,
                shallow_size: 24,
                references: vec![103],
                field_data: string_field_bytes(103, 1),
                kind: ObjectKind::Instance,
            },
        );

        graph.objects.insert(
            100,
            HeapObject {
                id: 100,
                class_id: 0,
                shallow_size: 10,
                references: Vec::new(),
                field_data: vec![0x00, 0x68, 0x00, 0x69],
                kind: ObjectKind::PrimitiveArray {
                    element_type: field_types::CHAR,
                    length: 2,
                },
            },
        );
        graph.objects.insert(
            101,
            HeapObject {
                id: 101,
                class_id: 0,
                shallow_size: 10,
                references: Vec::new(),
                field_data: vec![0x00, 0x68, 0x00, 0x69],
                kind: ObjectKind::PrimitiveArray {
                    element_type: field_types::CHAR,
                    length: 2,
                },
            },
        );
        graph.objects.insert(
            102,
            HeapObject {
                id: 102,
                class_id: 0,
                shallow_size: 8,
                references: Vec::new(),
                field_data: b"hola".to_vec(),
                kind: ObjectKind::PrimitiveArray {
                    element_type: field_types::BYTE,
                    length: 4,
                },
            },
        );
        graph.objects.insert(
            103,
            HeapObject {
                id: 103,
                class_id: 0,
                shallow_size: 8,
                references: Vec::new(),
                field_data: Vec::new(),
                kind: ObjectKind::PrimitiveArray {
                    element_type: field_types::BYTE,
                    length: 4,
                },
            },
        );

        graph
    }

    #[test]
    fn only_text_classes_are_text() {
        let mut graph = make_graph();
        assert!(extract_string_value(&graph, 10).is_some());
        graph.classes.get_mut(&2).unwrap().name = Some("java.util.LinkedHashMap$Entry".into());
        assert_eq!(extract_string_value(&graph, 10), None);
    }

    #[test]
    fn analyze_strings_extracts_values_and_duplicate_waste() {
        let graph = make_graph();
        let report = analyze_strings(&graph, None, 2, 2);

        assert_eq!(report.total_strings, 3);
        assert_eq!(report.total_string_bytes, 8);
        assert_eq!(report.unique_strings, 2);
        assert_eq!(report.duplicate_groups.len(), 1);
        assert_eq!(report.duplicate_groups[0].value, "hi");
        assert_eq!(report.duplicate_groups[0].count, 2);
        assert_eq!(report.duplicate_groups[0].total_wasted_bytes, 2);
        assert_eq!(report.total_duplicate_waste, 2);
        assert_eq!(report.top_strings_by_size.len(), 2);
        assert_eq!(report.top_strings_by_size[0].value, "hola");
        assert_eq!(report.top_strings_by_size[0].byte_length, 4);
        assert_eq!(report.top_strings_by_size[1].value, "hi");
    }

    #[test]
    fn extract_string_value_returns_none_for_missing_backing_data() {
        let graph = make_graph();
        assert_eq!(extract_string_value(&graph, 10).as_deref(), Some("hi"));
        assert_eq!(extract_string_value(&graph, 13), None);
    }
}
