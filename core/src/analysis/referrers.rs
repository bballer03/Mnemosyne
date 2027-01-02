//! Group-by-referrer analyzer (M8 Slice 8.B).
//!
//! Answers "which objects hold the most incoming references, and from
//! where?". The references are the ones of [`Snapshot::outgoing`], so an
//! instance counts for its class object too, and an object that references a
//! target twice counts once: MAT's inbound references.

use crate::analysis::smallest;
use crate::graph::DominatorTree;
use crate::hprof::ObjectId;
use crate::operation::until_stopped;
use crate::snapshot::Snapshot;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;

/// Up to this many distinct referrer classes are retained per entry,
/// sorted by count descending (ties broken alphabetically for determinism).
const MAX_TOP_REFERRER_CLASSES: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferrerEntry {
    pub object_id: String,
    pub class_name: String,
    pub retained_size: Option<u64>,
    pub referrer_count: usize,
    /// Up to 5 distinct referrer classes, sorted by count desc.
    pub top_referrer_classes: Vec<(String, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferrerReport {
    /// Top-N entries by `referrer_count` (tiebreak: `retained_size` desc).
    pub entries: Vec<ReferrerEntry>,
    /// Total number of objects considered before truncation to `top_n`.
    pub total_objects_considered: usize,
}

/// Rank every object in `graph` by the number of objects that reference it.
///
/// Ranking is `referrer_count` descending, tiebreak `retained_size`
/// descending (objects with no dominator tree available sort as if
/// `retained_size` were 0), final tiebreak `object_id` ascending for a
/// deterministic total order.
///
/// One pass over the references counts them, and a second one collects the
/// referrer classes of the `top_n` objects only.
pub fn analyze_by_referrer(
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
    top_n: usize,
) -> ReferrerReport {
    rank_by_referrer(graph, dominator, top_n, |_| true)
}

/// [`analyze_by_referrer`] over the objects whose number `ranks` accepts.
pub(crate) fn rank_by_referrer(
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
    top_n: usize,
    ranks: impl Fn(u32) -> bool,
) -> ReferrerReport {
    let id_size = graph.identifier_size() as usize;

    let total_objects_considered = graph.object_count();
    let mut counts = vec![0_u32; total_objects_considered];
    for_each_reference(graph, |_, target| counts[target as usize] += 1);

    let retained = dominator.map(DominatorTree::retained_sizes_by_number);
    // Most referred to first, then by retained size, then by address, which is
    // the order of the numbers.
    let ranked = smallest(
        top_n,
        (0..total_objects_considered as u32)
            .filter(|&number| ranks(number))
            .map(|number| {
                let size = retained.map(|sizes| sizes[number as usize]);
                (
                    Reverse(counts[number as usize]),
                    Reverse(size.unwrap_or(0)),
                    number,
                    size,
                )
            }),
    );
    drop(counts);

    let mut classes: HashMap<u32, HashMap<&str, usize>> = ranked
        .iter()
        .map(|&(_, _, number, _)| (number, HashMap::new()))
        .collect();
    for_each_reference(graph, |source, target| {
        if let Some(by_class) = classes.get_mut(&target) {
            let name = graph
                .class_name(graph.class_of(source))
                .unwrap_or("<unknown>");
            *by_class.entry(name).or_insert(0) += 1;
        }
    });

    let ids = graph.object_ids();
    let entries = ranked
        .into_iter()
        .map(
            |(Reverse(referrer_count), _, number, retained_size)| ReferrerEntry {
                object_id: format_object_id(ids.0[number as usize], id_size),
                class_name: graph
                    .class_name(graph.class_of(number))
                    .unwrap_or("<unknown>")
                    .to_string(),
                retained_size,
                referrer_count: referrer_count as usize,
                top_referrer_classes: top_referrer_classes(&classes[&number]),
            },
        )
        .collect();

    ReferrerReport {
        entries,
        total_objects_considered,
    }
}

/// Call `visit` once for each pair of an object and another object it
/// references, both by number.
fn for_each_reference(graph: &impl Snapshot, mut visit: impl FnMut(u32, u32)) {
    let mut targets: Vec<u32> = Vec::new();
    for source in until_stopped(0..graph.object_count() as u32) {
        targets.clear();
        targets.extend(graph.outgoing_numbers(source));
        targets.sort_unstable();
        targets.dedup();
        for &target in &targets {
            visit(source, target);
        }
    }
}

/// The [`MAX_TOP_REFERRER_CLASSES`] largest counts, descending, with an
/// alphabetical tiebreak for determinism.
fn top_referrer_classes(class_counts: &HashMap<&str, usize>) -> Vec<(String, usize)> {
    let mut top: Vec<(String, usize)> = class_counts
        .iter()
        .map(|(&name, &count)| (name.to_string(), count))
        .collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top.truncate(MAX_TOP_REFERRER_CLASSES);
    top
}

/// Render an object id as the same zero-padded hex string convention used
/// by `core::graph::gc_path` (`0x` + `2 * identifier_size` hex digits).
fn format_object_id(object_id: ObjectId, id_size: usize) -> String {
    let width = id_size * 2;
    format!("0x{object_id:0width$X}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::build_dominator_tree;
    use crate::hprof::{ClassInfo, GcRoot, GcRootType, HeapObject, ObjectGraph, ObjectKind};

    fn add_class(graph: &mut ObjectGraph, class_id: u64, name: &str) {
        graph.classes.insert(
            class_id,
            ClassInfo {
                class_obj_id: class_id,
                super_class_id: 0,
                class_loader_id: 0,
                instance_size: 16,
                name: Some(name.into()),
                instance_fields: Vec::new(),
                static_references: Vec::new(),
            },
        );
    }

    fn add_object(
        graph: &mut ObjectGraph,
        object_id: u64,
        class_id: u64,
        shallow_size: u64,
        references: &[u64],
    ) {
        graph.objects.insert(
            object_id,
            HeapObject {
                id: object_id,
                class_id,
                shallow_size,
                references: references.to_vec(),
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
    }

    fn add_root(graph: &mut ObjectGraph, object_id: u64) {
        graph.gc_roots.push(GcRoot {
            object_id,
            root_type: GcRootType::StickyClass,
        });
    }

    #[test]
    fn ranks_hot_object_first_and_groups_referrer_classes() {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 1, "com.example.Root");
        add_class(&mut graph, 2, "com.example.Hot");
        add_class(&mut graph, 3, "com.example.ClassA");
        add_class(&mut graph, 4, "com.example.ClassB");
        add_class(&mut graph, 5, "com.example.ClassC");

        // Hot(100) has 10 referrers across 3 classes: 4xClassA, 3xClassB, 3xClassC.
        let ref_a: Vec<u64> = (200..204).collect(); // 4 refs
        let ref_b: Vec<u64> = (300..303).collect(); // 3 refs
        let ref_c: Vec<u64> = (400..403).collect(); // 3 refs

        add_object(&mut graph, 100, 2, 20, &[]);
        for &id in &ref_a {
            add_object(&mut graph, id, 3, 5, &[100]);
        }
        for &id in &ref_b {
            add_object(&mut graph, id, 4, 5, &[100]);
        }
        for &id in &ref_c {
            add_object(&mut graph, id, 5, 5, &[100]);
        }

        let mut root_refs = vec![];
        root_refs.extend(&ref_a);
        root_refs.extend(&ref_b);
        root_refs.extend(&ref_c);
        add_object(&mut graph, 1, 1, 8, &root_refs);
        add_root(&mut graph, 1);

        let dominator = build_dominator_tree(&graph);
        let report = analyze_by_referrer(&graph, Some(&dominator), 5);

        assert_eq!(report.total_objects_considered, graph.objects.len());
        assert!(!report.entries.is_empty());

        let hot = &report.entries[0];
        assert_eq!(hot.class_name, "com.example.Hot");
        assert_eq!(hot.referrer_count, 10);
        assert_eq!(
            hot.top_referrer_classes,
            vec![
                ("com.example.ClassA".to_string(), 4),
                ("com.example.ClassB".to_string(), 3),
                ("com.example.ClassC".to_string(), 3),
            ]
        );
    }

    #[test]
    fn counts_class_references_and_each_referrer_once() {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 9, "java.lang.Class");
        add_class(&mut graph, 1, "com.example.Leaf");
        add_object(&mut graph, 1, 9, 16, &[]); // the class object of Leaf
        add_object(&mut graph, 100, 1, 16, &[1, 200, 200]);
        add_object(&mut graph, 200, 1, 16, &[]);

        let report = analyze_by_referrer(&graph, None, 10);
        let entry = |id| {
            let id = format_object_id(id, 8);
            report.entries.iter().find(|e| e.object_id == id).unwrap()
        };

        // 100 references its class twice over (class id and field), counted once.
        assert_eq!(entry(1).referrer_count, 2);
        assert_eq!(entry(200).referrer_count, 1);
    }

    #[test]
    fn ties_on_referrer_count_break_by_retained_size_desc() {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 1, "com.example.Root");
        add_class(&mut graph, 2, "com.example.TieA");
        add_class(&mut graph, 3, "com.example.TieB");
        add_class(&mut graph, 4, "com.example.RefTieA");
        add_class(&mut graph, 5, "com.example.RefTieB");
        add_class(&mut graph, 6, "com.example.ExtraBig");

        // TieA(50) and TieB(60) both have exactly 2 referrers each, but
        // TieA exclusively dominates a large object (ExtraBig), so its
        // retained size is much larger and it must sort first.
        add_object(&mut graph, 50, 2, 10, &[99]);
        add_object(&mut graph, 60, 3, 10, &[]);
        add_object(&mut graph, 99, 6, 1000, &[]);
        add_object(&mut graph, 71, 4, 5, &[50]);
        add_object(&mut graph, 72, 4, 5, &[50]);
        add_object(&mut graph, 81, 5, 5, &[60]);
        add_object(&mut graph, 82, 5, 5, &[60]);
        add_object(&mut graph, 1, 1, 8, &[71, 72, 81, 82]);
        add_root(&mut graph, 1);

        let dominator = build_dominator_tree(&graph);
        let report = analyze_by_referrer(&graph, Some(&dominator), 10);

        let tie_a_idx = report
            .entries
            .iter()
            .position(|e| e.class_name == "com.example.TieA")
            .expect("TieA present");
        let tie_b_idx = report
            .entries
            .iter()
            .position(|e| e.class_name == "com.example.TieB")
            .expect("TieB present");

        assert_eq!(report.entries[tie_a_idx].referrer_count, 2);
        assert_eq!(report.entries[tie_b_idx].referrer_count, 2);
        assert_eq!(report.entries[tie_a_idx].retained_size, Some(1010));
        assert_eq!(report.entries[tie_b_idx].retained_size, Some(10));
        assert!(
            tie_a_idx < tie_b_idx,
            "higher retained size must sort first on a referrer_count tie"
        );
    }

    #[test]
    fn no_dominator_tree_yields_none_retained_size() {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 1, "com.example.Leaf");
        add_object(&mut graph, 10, 1, 16, &[]);

        let report = analyze_by_referrer(&graph, None, 10);

        assert_eq!(report.entries.len(), 1);
        assert_eq!(report.entries[0].retained_size, None);
        assert_eq!(report.entries[0].referrer_count, 0);
        assert!(report.entries[0].top_referrer_classes.is_empty());
    }

    #[test]
    fn top_n_truncates_entries_but_not_total_objects_considered() {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 1, "com.example.Leaf");
        for id in 1..=5u64 {
            add_object(&mut graph, id, 1, 16, &[]);
        }

        let report = analyze_by_referrer(&graph, None, 2);

        assert_eq!(report.total_objects_considered, 5);
        assert_eq!(report.entries.len(), 2);
    }
}
