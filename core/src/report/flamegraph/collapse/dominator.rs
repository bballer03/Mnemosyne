use crate::operation::{stop_asked, OperationPhase, Progress};
use crate::snapshot::Snapshot;
use std::{cmp::Reverse, collections::HashMap};

use crate::{
    graph::DominatorTree,
    hprof::ClassId,
    report::flamegraph::{CollapseOptions, FlameRoot, FoldedStack, FoldedStacks},
};

/// All objects with the same classes on their way down the dominator tree.
struct Node {
    parent: usize,
    class_id: ClassId,
    depth: usize,
    shallow: u64,
}

/// One stack per path of classes, weighing the shallow size of the objects at
/// its end, so that a frame is as wide as its objects' retained size.
pub fn collapse_dominator(
    graph: &impl Snapshot,
    dom: &DominatorTree,
    opts: &CollapseOptions,
) -> FoldedStacks {
    let nodes = merge_by_class_path(graph, dom);
    let heap_bytes = graph.total_shallow_size();
    let threshold = heap_bytes as f64 * opts.min_fraction.max(0.0);

    // Choose before building any names: a linked list has a path per element,
    // and all of them together are too long to write out.
    let mut order = (1..nodes.len())
        .filter(|&index| nodes[index].shallow > 0 && nodes[index].shallow as f64 >= threshold)
        .collect::<Vec<_>>();
    order.sort_by_key(|&index| (Reverse(nodes[index].shallow), nodes[index].depth, index));
    let mut frames_left = opts.max_frames;
    order.retain(|&index| {
        let fits = nodes[index].depth <= frames_left;
        if fits {
            frames_left -= nodes[index].depth;
        }
        fits
    });

    let stacks = order
        .into_iter()
        .map(|index| FoldedStack {
            frames: build_frames(graph, &nodes, index),
            weight: nodes[index].shallow,
        })
        .collect();

    let mut collapsed = FoldedStacks::new(FlameRoot::Dominator, stacks, heap_bytes);
    collapsed.total_weight = nodes.iter().map(|node| node.shallow).sum();
    collapsed.truncated_to_other = collapsed.not_shown();
    collapsed
}

/// The dominator tree with siblings of one class merged. Entry 0 is the root.
fn merge_by_class_path(graph: &impl Snapshot, dom: &DominatorTree) -> Vec<Node> {
    let mut nodes = vec![Node {
        parent: 0,
        class_id: 0,
        depth: 1,
        shallow: 0,
    }];
    let mut merged: HashMap<(usize, ClassId), usize> = HashMap::new();
    let mut pending = vec![(0_u32, 0)];
    let mut progress = Progress::new(OperationPhase::Analyzing, "objects", dom.node_count());

    while let Some((node, parent)) = pending.pop().filter(|_| !stop_asked()) {
        // Siblings are often of one class, as the elements of an array are.
        let mut last: Option<(ClassId, usize)> = None;
        for &child in dom.children(node) {
            let number = child - 1;
            let class_id = graph.class_of(number);
            let index = match last {
                Some((class, index)) if class == class_id => index,
                _ => *merged.entry((parent, class_id)).or_insert_with(|| {
                    nodes.push(Node {
                        parent,
                        class_id,
                        depth: nodes[parent].depth + 1,
                        shallow: 0,
                    });
                    nodes.len() - 1
                }),
            };
            last = Some((class_id, index));
            nodes[index].shallow += graph.shallow_size(number);
            progress.step();
            if !dom.children(child).is_empty() {
                pending.push((child, index));
            }
        }
    }
    progress.finish();

    nodes
}

fn build_frames(graph: &impl Snapshot, nodes: &[Node], mut index: usize) -> Vec<String> {
    let mut frames = Vec::with_capacity(nodes[index].depth);
    while index != 0 {
        frames.push(frame_name(graph, nodes[index].class_id));
        index = nodes[index].parent;
    }
    frames.push(String::from("<gc-root>"));
    frames.reverse();
    frames
}

fn frame_name(graph: &impl Snapshot, class_id: ClassId) -> String {
    graph
        .class_name(class_id)
        .map(str::to_string)
        .unwrap_or_else(|| format!("<unknown class id={class_id}>"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        graph::build_dominator_tree,
        hprof::{ClassInfo, GcRoot, GcRootType, HeapObject, ObjectGraph, ObjectKind},
        report::flamegraph::FoldedStack,
    };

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

    fn synthetic_graph() -> (ObjectGraph, DominatorTree) {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 0x100, "com.example.Root");
        add_class(&mut graph, 0x200, "com.example.Left");
        add_class(&mut graph, 0x300, "com.example.Right");

        graph.objects.insert(
            1,
            HeapObject {
                id: 1,
                class_id: 0x100,
                shallow_size: 5,
                references: vec![2, 3],
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            2,
            HeapObject {
                id: 2,
                class_id: 0x200,
                shallow_size: 10,
                references: Vec::new(),
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            3,
            HeapObject {
                id: 3,
                class_id: 0x300,
                shallow_size: 20,
                references: Vec::new(),
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
        graph.gc_roots.push(GcRoot {
            object_id: 1,
            root_type: GcRootType::StickyClass,
        });

        let dom = build_dominator_tree(&graph);
        (graph, dom)
    }

    #[test]
    fn dominator_collapse_synthetic_graph_produces_expected_stacks() {
        let (graph, dom) = synthetic_graph();

        let collapsed = collapse_dominator(&graph, &dom, &CollapseOptions::default());

        assert_eq!(collapsed.strategy, FlameRoot::Dominator);
        assert_eq!(
            collapsed.stacks,
            vec![
                FoldedStack {
                    frames: vec![
                        "<gc-root>".into(),
                        "com.example.Root".into(),
                        "com.example.Right".into(),
                    ],
                    weight: 20,
                },
                FoldedStack {
                    frames: vec![
                        "<gc-root>".into(),
                        "com.example.Root".into(),
                        "com.example.Left".into(),
                    ],
                    weight: 10,
                },
                FoldedStack {
                    frames: vec!["<gc-root>".into(), "com.example.Root".into()],
                    weight: 5,
                },
            ]
        );
        assert_eq!(collapsed.total_weight, 35);
        assert_eq!(collapsed.heap_bytes, 35);
    }

    #[test]
    fn dominator_collapse_total_weight_invariant_holds() {
        let (graph, dom) = synthetic_graph();
        let collapsed = collapse_dominator(
            &graph,
            &dom,
            &CollapseOptions {
                min_fraction: 0.4,
                max_frames: usize::MAX,
            },
        );

        let stack_weight_sum: u64 = collapsed.stacks.iter().map(|stack| stack.weight).sum();
        assert_eq!(
            collapsed.total_weight,
            stack_weight_sum + collapsed.truncated_to_other
        );
        assert!(collapsed.truncated_to_other > 0);
    }
}
