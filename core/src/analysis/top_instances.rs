use crate::analysis::smallest;
use crate::graph::DominatorTree;
use crate::hprof::ObjectId;
use crate::snapshot::Snapshot;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LargestInstance {
    pub object_id: ObjectId,
    pub class_name: String,
    pub shallow_size: u64,
    pub retained_size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopInstancesReport {
    pub instances: Vec<LargestInstance>,
    pub total_count: usize,
}

pub fn find_top_instances(
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
    top_n: usize,
) -> TopInstancesReport {
    let retained = dominator.map(DominatorTree::retained_sizes_by_number);
    let total_count = graph.object_count();
    // Largest first: by retained size where there is a tree, then shallow size,
    // then address, which is the order of the numbers.
    let largest = smallest(
        top_n,
        (0..total_count as u32).map(|number| {
            let shallow = graph.shallow_size(number);
            let primary = retained.map_or(shallow, |sizes| sizes[number as usize]);
            (Reverse(primary), Reverse(shallow), number)
        }),
    );

    let ids = graph.object_ids();
    let instances = largest
        .into_iter()
        .map(|(_, Reverse(shallow_size), number)| LargestInstance {
            object_id: ids.0[number as usize],
            class_name: graph
                .class_name(graph.class_of(number))
                .unwrap_or("<unknown>")
                .to_string(),
            shallow_size,
            retained_size: retained.map(|sizes| sizes[number as usize]),
        })
        .collect();

    TopInstancesReport {
        instances,
        total_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::build_dominator_tree;
    use crate::hprof::{
        ClassInfo, FieldDescriptor, GcRoot, GcRootType, HeapObject, ObjectGraph, ObjectKind,
    };

    fn make_graph() -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        graph.classes.insert(
            100,
            ClassInfo {
                class_obj_id: 100,
                super_class_id: 0,
                class_loader_id: 0,
                instance_size: 0,
                name: Some("com.example.Root".into()),
                instance_fields: Vec::new(),
                static_references: Vec::new(),
            },
        );
        graph.classes.insert(
            200,
            ClassInfo {
                class_obj_id: 200,
                super_class_id: 0,
                class_loader_id: 0,
                instance_size: 0,
                name: Some("com.example.Payload".into()),
                instance_fields: Vec::<FieldDescriptor>::new(),
                static_references: Vec::new(),
            },
        );

        graph.objects.insert(
            1,
            HeapObject {
                id: 1,
                class_id: 100,
                shallow_size: 10,
                references: vec![2, 3],
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            2,
            HeapObject {
                id: 2,
                class_id: 200,
                shallow_size: 40,
                references: Vec::new(),
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            3,
            HeapObject {
                id: 3,
                class_id: 200,
                shallow_size: 30,
                references: vec![4],
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            4,
            HeapObject {
                id: 4,
                class_id: 200,
                shallow_size: 50,
                references: Vec::new(),
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );

        graph.gc_roots.push(GcRoot {
            object_id: 1,
            root_type: GcRootType::StickyClass,
        });

        graph
    }

    #[test]
    fn top_instances_uses_shallow_size_without_dominator() {
        let graph = make_graph();
        let report = find_top_instances(&graph, None, 2);

        assert_eq!(report.total_count, 4);
        assert_eq!(report.instances.len(), 2);
        assert_eq!(report.instances[0].object_id, 4);
        assert_eq!(report.instances[0].shallow_size, 50);
        assert_eq!(report.instances[0].retained_size, None);
        assert_eq!(report.instances[1].object_id, 2);
    }

    #[test]
    fn top_instances_uses_retained_size_with_dominator() {
        let graph = make_graph();
        let dominator = build_dominator_tree(&graph);
        let report = find_top_instances(&graph, Some(&dominator), 3);

        assert_eq!(report.total_count, 4);
        assert_eq!(report.instances.len(), 3);
        assert_eq!(report.instances[0].object_id, 1);
        assert_eq!(report.instances[0].retained_size, Some(130));
        assert_eq!(report.instances[1].object_id, 3);
        assert_eq!(report.instances[1].retained_size, Some(80));
        assert_eq!(report.instances[2].object_id, 4);
        assert_eq!(report.instances[2].retained_size, Some(50));
    }
}
