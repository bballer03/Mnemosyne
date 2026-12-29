use crate::graph::{group_retained_sizes, DominatorTree};
use crate::hprof::{read_field, FieldValue, HeapObject, ObjectGraph, ObjectId, ObjectKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionInfo {
    pub object_id: ObjectId,
    pub collection_type: String,
    pub size: usize,
    pub capacity: Option<usize>,
    pub fill_ratio: Option<f64>,
    pub shallow_bytes: u64,
    pub retained_bytes: Option<u64>,
    pub waste_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionTypeSummary {
    pub count: usize,
    pub total_shallow: u64,
    pub total_retained: u64,
    pub total_waste: u64,
    pub avg_fill_ratio: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionReport {
    pub total_collections: usize,
    pub total_waste_bytes: u64,
    pub empty_collections: usize,
    pub oversized_collections: Vec<CollectionInfo>,
    pub summary_by_type: HashMap<String, CollectionTypeSummary>,
    /// Collections with a smaller backing array are left out of every number.
    pub min_capacity: usize,
    /// Collections left out because their size or capacity is not available.
    pub unread_collections: usize,
}

pub fn inspect_collections(
    graph: &ObjectGraph,
    dominator: Option<&DominatorTree>,
    min_capacity: usize,
) -> CollectionReport {
    let hashset_backing_maps = collect_hashset_backing_maps(graph);
    let mut collections = Vec::new();
    let mut unread_collections = 0;

    for object in graph.objects.values() {
        let Some(class_name) = graph.class_name(object.class_id) else {
            continue;
        };
        let normalized = class_name.to_string();

        let sizes = match normalized.as_str() {
            "java.util.HashMap" if !hashset_backing_maps.contains(&object.id) => {
                size_and_capacity(graph, object, "size", "table")
            }
            "java.util.ArrayList" => size_and_capacity(graph, object, "size", "elementData"),
            "java.util.HashSet" => hash_set_sizes(graph, object),
            "java.util.concurrent.ConcurrentHashMap" => concurrent_hash_map_sizes(graph, object),
            _ => continue,
        };
        let Some((size, capacity)) = sizes else {
            unread_collections += 1;
            continue;
        };
        if capacity >= min_capacity {
            collections.push(build_collection_info(
                graph, dominator, object, normalized, size, capacity,
            ));
        }
    }

    collections.sort_by(|left, right| {
        right
            .waste_bytes
            .cmp(&left.waste_bytes)
            .then_with(|| left.object_id.cmp(&right.object_id))
    });

    let total_collections = collections.len();
    let total_waste_bytes = collections.iter().map(|info| info.waste_bytes).sum();
    let empty_collections = collections.iter().filter(|info| info.size == 0).count();
    let oversized_collections = collections
        .iter()
        .filter(|info| info.fill_ratio.is_some_and(|ratio| ratio <= 0.25))
        .cloned()
        .collect();

    let mut summary_by_type: HashMap<String, CollectionTypeSummary> = HashMap::new();
    let mut fill_ratio_totals: HashMap<String, (f64, usize)> = HashMap::new();
    for info in &collections {
        let entry = summary_by_type
            .entry(info.collection_type.clone())
            .or_insert(CollectionTypeSummary {
                count: 0,
                total_shallow: 0,
                total_retained: 0,
                total_waste: 0,
                avg_fill_ratio: 0.0,
            });

        entry.count += 1;
        entry.total_shallow += info.shallow_bytes;
        entry.total_waste += info.waste_bytes;

        if let Some(fill_ratio) = info.fill_ratio {
            let ratio_entry = fill_ratio_totals
                .entry(info.collection_type.clone())
                .or_insert((0.0, 0));
            ratio_entry.0 += fill_ratio;
            ratio_entry.1 += 1;
        }
    }

    // A type retains its members together, not one by one: they can nest.
    if dominator.is_some() {
        let types: Vec<&String> = summary_by_type.keys().collect();
        let type_of: HashMap<ObjectId, usize> = collections
            .iter()
            .filter_map(|info| {
                let group = types
                    .iter()
                    .position(|name| **name == info.collection_type)?;
                Some((info.object_id, group))
            })
            .collect();
        let retained = group_retained_sizes(graph, types.len(), |object| {
            type_of.get(&object.id).copied()
        });
        let totals: Vec<(String, u64)> = types.into_iter().cloned().zip(retained).collect();
        for (name, total) in totals {
            if let Some(summary) = summary_by_type.get_mut(&name) {
                summary.total_retained = total;
            }
        }
    }

    for (collection_type, summary) in &mut summary_by_type {
        if let Some((ratio_sum, ratio_count)) = fill_ratio_totals.get(collection_type) {
            if *ratio_count > 0 {
                summary.avg_fill_ratio = ratio_sum / *ratio_count as f64;
            }
        }
    }

    CollectionReport {
        total_collections,
        total_waste_bytes,
        empty_collections,
        oversized_collections,
        summary_by_type,
        min_capacity,
        unread_collections,
    }
}

fn collect_hashset_backing_maps(graph: &ObjectGraph) -> HashSet<ObjectId> {
    graph
        .objects
        .values()
        .filter_map(|object| {
            let class_name = graph.class_name(object.class_id)?;
            if class_name != "java.util.HashSet" {
                return None;
            }

            match read_field(object, &graph.classes, "map", graph.identifier_size) {
                Some(FieldValue::ObjectRef(Some(map_id))) => Some(map_id),
                _ => None,
            }
        })
        .collect()
}

/// The size field, and the length of the backing array: 0 for one not yet
/// allocated.
fn size_and_capacity(
    graph: &ObjectGraph,
    object: &HeapObject,
    size_field: &str,
    array_field: &str,
) -> Option<(usize, usize)> {
    let size = int_like_to_usize(field(graph, object, size_field)?)?;
    Some((size, array_field_length(graph, object, array_field)?))
}

fn hash_set_sizes(graph: &ObjectGraph, object: &HeapObject) -> Option<(usize, usize)> {
    match field(graph, object, "map")? {
        FieldValue::ObjectRef(Some(map_id)) => {
            size_and_capacity(graph, graph.objects.get(&map_id)?, "size", "table")
        }
        _ => None,
    }
}

/// What `size()` returns is `baseCount` plus the `counterCells`, which take the
/// updates of contending threads. Before Java 8 the map is split into segments.
fn concurrent_hash_map_sizes(graph: &ObjectGraph, object: &HeapObject) -> Option<(usize, usize)> {
    // Java 8 and later keep the field for serialization, and leave it null.
    if let Some(FieldValue::ObjectRef(Some(segments))) = field(graph, object, "segments") {
        let mut totals = (0, 0);
        for id in &graph.objects.get(&segments)?.references {
            let segment = graph.objects.get(id)?;
            let (size, capacity) = size_and_capacity(graph, segment, "count", "table")?;
            totals = (totals.0 + size, totals.1 + capacity);
        }
        return Some(totals);
    }

    let FieldValue::Long(mut size) = field(graph, object, "baseCount")? else {
        return None;
    };
    if let FieldValue::ObjectRef(Some(cells)) = field(graph, object, "counterCells")? {
        for id in &graph.objects.get(&cells)?.references {
            let FieldValue::Long(value) = field(graph, graph.objects.get(id)?, "value")? else {
                return None;
            };
            size = size.wrapping_add(value);
        }
    }
    // Removals under way can leave the sum below zero; `size()` says 0 then.
    let size = usize::try_from(size.max(0)).ok()?;
    Some((size, array_field_length(graph, object, "table")?))
}

fn build_collection_info(
    graph: &ObjectGraph,
    dominator: Option<&DominatorTree>,
    object: &HeapObject,
    collection_type: String,
    size: usize,
    capacity: usize,
) -> CollectionInfo {
    let waste_slots = capacity.saturating_sub(size) as u64;
    CollectionInfo {
        object_id: object.id,
        collection_type,
        size,
        capacity: Some(capacity),
        // No array, so there is no fill ratio to speak of.
        fill_ratio: (capacity > 0).then_some(size as f64 / capacity as f64),
        shallow_bytes: object.shallow_size,
        retained_bytes: dominator.map(|dom| dom.retained_size(object.id)),
        waste_bytes: waste_slots * u64::from(graph.reference_size),
    }
}

fn field(graph: &ObjectGraph, object: &HeapObject, name: &str) -> Option<FieldValue> {
    read_field(object, &graph.classes, name, graph.identifier_size)
}

fn array_field_length(graph: &ObjectGraph, object: &HeapObject, name: &str) -> Option<usize> {
    match field(graph, object, name)? {
        FieldValue::ObjectRef(Some(array_id)) => array_length(graph, array_id),
        FieldValue::ObjectRef(None) => Some(0),
        _ => None,
    }
}

fn array_length(graph: &ObjectGraph, array_id: ObjectId) -> Option<usize> {
    let array_object = graph.objects.get(&array_id)?;
    match array_object.kind {
        ObjectKind::ObjectArray { length } | ObjectKind::PrimitiveArray { length, .. } => {
            usize::try_from(length).ok()
        }
        ObjectKind::Instance => None,
    }
}

fn int_like_to_usize(value: FieldValue) -> Option<usize> {
    match value {
        FieldValue::Int(value) => usize::try_from(value).ok(),
        FieldValue::Long(value) => usize::try_from(value).ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::build_dominator_tree;
    use crate::hprof::{
        field_types, ClassInfo, FieldDescriptor, GcRoot, GcRootType, HeapObject, ObjectGraph,
        ObjectKind,
    };

    fn add_class(graph: &mut ObjectGraph, class_id: u64, name: &str, fields: Vec<FieldDescriptor>) {
        graph.classes.insert(
            class_id,
            ClassInfo {
                class_obj_id: class_id,
                super_class_id: 0,
                class_loader_id: 0,
                instance_size: 0,
                name: Some(name.into()),
                instance_fields: fields,
                static_references: Vec::new(),
            },
        );
    }

    fn ref_bytes(id: u64) -> Vec<u8> {
        id.to_be_bytes().to_vec()
    }

    fn int_bytes(value: i32) -> Vec<u8> {
        value.to_be_bytes().to_vec()
    }

    fn long_bytes(value: i64) -> Vec<u8> {
        value.to_be_bytes().to_vec()
    }

    fn make_graph() -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        add_class(
            &mut graph,
            1,
            "java.util.HashMap",
            vec![
                FieldDescriptor {
                    name: Some("size".into()),
                    field_type: field_types::INT,
                },
                FieldDescriptor {
                    name: Some("table".into()),
                    field_type: field_types::OBJECT,
                },
            ],
        );
        add_class(
            &mut graph,
            2,
            "java.util.ArrayList",
            vec![
                FieldDescriptor {
                    name: Some("size".into()),
                    field_type: field_types::INT,
                },
                FieldDescriptor {
                    name: Some("elementData".into()),
                    field_type: field_types::OBJECT,
                },
            ],
        );
        add_class(
            &mut graph,
            3,
            "java.util.HashSet",
            vec![FieldDescriptor {
                name: Some("map".into()),
                field_type: field_types::OBJECT,
            }],
        );
        add_class(
            &mut graph,
            4,
            "java.util.concurrent.ConcurrentHashMap",
            vec![
                FieldDescriptor {
                    name: Some("table".into()),
                    field_type: field_types::OBJECT,
                },
                FieldDescriptor {
                    name: Some("baseCount".into()),
                    field_type: field_types::LONG,
                },
                FieldDescriptor {
                    name: Some("counterCells".into()),
                    field_type: field_types::OBJECT,
                },
            ],
        );

        graph.objects.insert(
            10,
            HeapObject {
                id: 10,
                class_id: 1,
                shallow_size: 48,
                references: vec![100],
                field_data: [int_bytes(2), ref_bytes(100)].concat(),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            11,
            HeapObject {
                id: 11,
                class_id: 2,
                shallow_size: 32,
                references: vec![101],
                field_data: [int_bytes(0), ref_bytes(101)].concat(),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            12,
            HeapObject {
                id: 12,
                class_id: 3,
                shallow_size: 24,
                references: vec![13],
                field_data: ref_bytes(13),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            13,
            HeapObject {
                id: 13,
                class_id: 1,
                shallow_size: 48,
                references: vec![102],
                field_data: [int_bytes(1), ref_bytes(102)].concat(),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            14,
            HeapObject {
                id: 14,
                class_id: 4,
                shallow_size: 56,
                references: vec![103],
                field_data: [ref_bytes(103), long_bytes(3), ref_bytes(0)].concat(),
                kind: ObjectKind::Instance,
            },
        );

        graph.objects.insert(
            100,
            HeapObject {
                id: 100,
                class_id: 0,
                shallow_size: 80,
                references: vec![200, 201],
                field_data: Vec::new(),
                kind: ObjectKind::ObjectArray { length: 16 },
            },
        );
        graph.objects.insert(
            101,
            HeapObject {
                id: 101,
                class_id: 0,
                shallow_size: 32,
                references: Vec::new(),
                field_data: Vec::new(),
                kind: ObjectKind::ObjectArray { length: 4 },
            },
        );
        graph.objects.insert(
            102,
            HeapObject {
                id: 102,
                class_id: 0,
                shallow_size: 48,
                references: vec![300],
                field_data: Vec::new(),
                kind: ObjectKind::ObjectArray { length: 8 },
            },
        );
        graph.objects.insert(
            103,
            HeapObject {
                id: 103,
                class_id: 0,
                shallow_size: 96,
                references: vec![400, 401, 402],
                field_data: Vec::new(),
                kind: ObjectKind::ObjectArray { length: 12 },
            },
        );

        graph.gc_roots.push(GcRoot {
            object_id: 10,
            root_type: GcRootType::StickyClass,
        });
        graph.gc_roots.push(GcRoot {
            object_id: 11,
            root_type: GcRootType::StickyClass,
        });
        graph.gc_roots.push(GcRoot {
            object_id: 12,
            root_type: GcRootType::StickyClass,
        });
        graph.gc_roots.push(GcRoot {
            object_id: 14,
            root_type: GcRootType::StickyClass,
        });

        graph
    }

    #[test]
    fn inspect_collections_reports_supported_types() {
        let graph = make_graph();
        let dominator = build_dominator_tree(&graph);

        let report = inspect_collections(&graph, Some(&dominator), 4);

        assert_eq!(report.total_collections, 4);
        assert_eq!(report.empty_collections, 1);
        assert_eq!(report.total_waste_bytes, (14 + 4 + 7 + 9) * 8);
        assert_eq!(report.oversized_collections.len(), 4);

        let hashmap = report
            .summary_by_type
            .get("java.util.HashMap")
            .expect("hashmap summary");
        assert_eq!(hashmap.count, 1);
        assert_eq!(hashmap.total_waste, 14 * 8);

        let hashset = report
            .summary_by_type
            .get("java.util.HashSet")
            .expect("hashset summary");
        assert_eq!(hashset.count, 1);
        assert!((hashset.avg_fill_ratio - 0.125).abs() < f64::EPSILON);

        let chm = report
            .summary_by_type
            .get("java.util.concurrent.ConcurrentHashMap")
            .expect("concurrent hashmap summary");
        assert_eq!(chm.count, 1);
        assert!((chm.avg_fill_ratio - 0.25).abs() < f64::EPSILON);
    }

    #[test]
    fn inspect_collections_skips_small_capacities() {
        let graph = make_graph();
        let report = inspect_collections(&graph, None, 10);

        assert_eq!(report.total_collections, 2);
        assert!(report.summary_by_type.contains_key("java.util.HashMap"));
        assert!(report
            .summary_by_type
            .contains_key("java.util.concurrent.ConcurrentHashMap"));
        assert!(!report.summary_by_type.contains_key("java.util.ArrayList"));
        assert!(!report.summary_by_type.contains_key("java.util.HashSet"));
    }
}
