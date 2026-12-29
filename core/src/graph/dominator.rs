use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::errors::{CoreError, CoreResult};
use crate::hprof::{ObjectGraph, ObjectId};
use crate::operation::{NoopOperationObserver, OperationObserver};

/// Virtual super-root ID that doesn't collide with real HPROF object IDs.
pub const VIRTUAL_ROOT_ID: ObjectId = u64::MAX;
const CANCELLATION_CHECK_INTERVAL: usize = 1024;

fn ensure_not_cancelled(observer: &dyn OperationObserver) -> CoreResult<()> {
    if observer.is_cancelled() {
        Err(CoreError::OperationCancelled)
    } else {
        Ok(())
    }
}

/// The result of dominator tree computation over an `ObjectGraph`.
///
/// Built by [`build_dominator_tree`], which creates a virtual super-root
/// connected to every GC root present in the objects map, runs the
/// Lengauer-Tarjan algorithm, and computes retained sizes in a single post-order pass.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DominatorTree {
    /// Map from each object ID to its immediate dominator's object ID.
    /// The virtual super-root is represented as [`VIRTUAL_ROOT_ID`].
    immediate_dominators: HashMap<ObjectId, ObjectId>,

    /// Map from each object ID to the list of objects it immediately dominates.
    dominated_children: HashMap<ObjectId, Vec<ObjectId>>,

    /// Retained size per object (accumulated shallow sizes of dominated subtree).
    retained_sizes: HashMap<ObjectId, u64>,
}

/// Build a dominator tree from the given object graph.
///
/// 1. Creates a virtual super-root connected to all GC-root object IDs that
///    exist in `graph.objects`.
/// 2. Numbers the objects and lists their references in flat arrays.
/// 3. Runs Lengauer-Tarjan from the virtual root.
/// 4. Computes retained sizes via post-order traversal.
pub fn build_dominator_tree(graph: &ObjectGraph) -> DominatorTree {
    build_dominator_tree_controlled(graph, &NoopOperationObserver)
        .expect("the no-op observer cannot cancel dominator construction")
}

/// Build a dominator tree with bounded cooperative cancellation checkpoints.
pub fn build_dominator_tree_controlled(
    graph: &ObjectGraph,
    observer: &dyn OperationObserver,
) -> CoreResult<DominatorTree> {
    ensure_not_cancelled(observer)?;
    if graph.objects.is_empty() {
        return Ok(DominatorTree {
            immediate_dominators: HashMap::new(),
            dominated_children: HashMap::new(),
            retained_sizes: HashMap::new(),
        });
    }

    // -- 1. Number the objects ----------------------------------------------
    // Node 0 is the virtual super-root, node `i + 1` is `ids[i]`.
    let ids: Vec<ObjectId> = graph.objects.keys().copied().collect();
    let node_count = u32::try_from(ids.len() + 1).expect("fewer than 2^32 objects");
    let node_of: HashMap<ObjectId, u32> = ids.iter().copied().zip(1..node_count).collect();

    // -- 2. Edges: the roots, then the references of each object ------------
    let mut edges = Edges::with_capacity(ids.len() + 1);
    edges
        .targets
        .extend(graph.root_object_ids().iter().map(|id| node_of[id]));
    edges.end_node();
    for (index, id) in ids.iter().enumerate() {
        if index.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        let references = graph.outgoing(&graph.objects[id]);
        edges
            .targets
            .extend(references.filter_map(|target| node_of.get(&target).copied()));
        edges.end_node();
    }
    drop(node_of);

    // -- 3. Run dominators --------------------------------------------------
    let dominators = immediate_dominators_of(&edges, observer)?;

    // -- 4. Back to object ids ----------------------------------------------
    let mut immediate_dominators: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut dominated_children: HashMap<ObjectId, Vec<ObjectId>> = HashMap::new();

    for (index, (&obj_id, &dominator)) in ids.iter().zip(&dominators[1..]).enumerate() {
        if index.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        let idom_id = match dominator {
            NONE => continue, // unreachable
            0 => VIRTUAL_ROOT_ID,
            node => ids[node as usize - 1],
        };
        immediate_dominators.insert(obj_id, idom_id);
        dominated_children.entry(idom_id).or_default().push(obj_id);
    }

    // -- 5. Compute retained sizes (post-order) ----------------------------
    let retained_sizes = compute_retained_sizes_controlled(graph, &dominated_children, observer)?;

    Ok(DominatorTree {
        immediate_dominators,
        dominated_children,
        retained_sizes,
    })
}

const NONE: u32 = u32::MAX;

/// Outgoing edges of nodes `0..n` in two flat arrays.
struct Edges {
    /// The edges of node `i` are `targets[starts[i]..starts[i + 1]]`.
    starts: Vec<usize>,
    targets: Vec<u32>,
}

impl Edges {
    fn with_capacity(nodes: usize) -> Self {
        let mut starts = Vec::with_capacity(nodes + 1);
        starts.push(0);
        Self {
            starts,
            targets: Vec::new(),
        }
    }

    /// The targets pushed since the last call belong to the next node.
    fn end_node(&mut self) {
        self.starts.push(self.targets.len());
    }

    fn node_count(&self) -> usize {
        self.starts.len() - 1
    }

    fn of(&self, node: u32) -> &[u32] {
        &self.targets[self.starts[node as usize]..self.starts[node as usize + 1]]
    }
}

/// Immediate dominator of each node, seen from node 0. [`NONE`] for node 0 and
/// for nodes it does not reach.
///
/// The simple version of Lengauer and Tarjan, "A Fast Algorithm for Finding
/// Dominators in a Flowgraph" (1979): O(m log n) for every graph shape. Heaps
/// hold chains of millions of objects, so nothing here recurses, and iterative
/// methods that walk up the tree for each node are not an option.
fn immediate_dominators_of(
    edges: &Edges,
    observer: &dyn OperationObserver,
) -> CoreResult<Vec<u32>> {
    // Depth-first numbering. From here on a vertex is its number, so an
    // ancestor is always smaller than its descendants.
    let mut number = vec![NONE; edges.node_count()];
    let mut node_at = vec![0u32];
    let mut parent = vec![NONE];
    let mut stack = vec![(0u32, 0usize)];
    number[0] = 0;
    while let Some((node, next)) = stack.last_mut() {
        let Some(&target) = edges.of(*node).get(*next) else {
            stack.pop();
            continue;
        };
        *next += 1;
        if number[target as usize] == NONE {
            if node_at.len().is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
                ensure_not_cancelled(observer)?;
            }
            parent.push(number[*node as usize]);
            number[target as usize] = node_at.len() as u32;
            node_at.push(target);
            stack.push((target, 0));
        }
    }
    let count = node_at.len();

    // Incoming edges between the reached vertices.
    let mut starts = vec![0usize; count + 1];
    for &node in &node_at {
        for &target in edges.of(node) {
            starts[number[target as usize] as usize + 1] += 1;
        }
    }
    for vertex in 0..count {
        starts[vertex + 1] += starts[vertex];
    }
    let mut sources = vec![0u32; starts[count]];
    let mut free = starts.clone();
    for (vertex, &node) in node_at.iter().enumerate() {
        for &target in edges.of(node) {
            let slot = &mut free[number[target as usize] as usize];
            sources[*slot] = vertex as u32;
            *slot += 1;
        }
    }
    drop(free);

    let mut forest = Forest {
        semi: (0..count as u32).collect(),
        label: (0..count as u32).collect(),
        ancestor: vec![NONE; count],
        path: Vec::new(),
    };
    let mut dominator = vec![NONE; count];
    // Vertices waiting under their semidominator, as linked lists.
    let mut waiting = vec![NONE; count];
    let mut next_waiting = vec![NONE; count];

    for vertex in (1..count).rev() {
        if vertex.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        for &source in &sources[starts[vertex]..starts[vertex + 1]] {
            let best = forest.lowest(source);
            forest.semi[vertex] = forest.semi[vertex].min(forest.semi[best as usize]);
        }
        let semi = forest.semi[vertex] as usize;
        next_waiting[vertex] = waiting[semi];
        waiting[semi] = vertex as u32;

        let above = parent[vertex];
        forest.ancestor[vertex] = above;
        let mut ready = std::mem::replace(&mut waiting[above as usize], NONE);
        while ready != NONE {
            let best = forest.lowest(ready);
            dominator[ready as usize] = if forest.semi[best as usize] < forest.semi[ready as usize]
            {
                best // its dominator is the same, and is known later
            } else {
                above
            };
            ready = next_waiting[ready as usize];
        }
    }
    for vertex in 1..count {
        if dominator[vertex] != forest.semi[vertex] {
            dominator[vertex] = dominator[dominator[vertex] as usize];
        }
    }

    let mut result = vec![NONE; edges.node_count()];
    for vertex in 1..count {
        result[node_at[vertex] as usize] = node_at[dominator[vertex] as usize];
    }
    Ok(result)
}

/// The part of the depth-first tree that is already processed.
struct Forest {
    semi: Vec<u32>,
    label: Vec<u32>,
    ancestor: Vec<u32>,
    path: Vec<u32>,
}

impl Forest {
    /// The vertex with the lowest semidominator on the way from `vertex` up to
    /// the root of its tree, without that root. Shortens the way it took.
    fn lowest(&mut self, vertex: u32) -> u32 {
        if self.ancestor[vertex as usize] == NONE {
            return self.label[vertex as usize];
        }
        let mut current = vertex;
        loop {
            let above = self.ancestor[current as usize];
            if self.ancestor[above as usize] == NONE {
                break;
            }
            self.path.push(current);
            current = above;
        }
        while let Some(current) = self.path.pop() {
            let current = current as usize;
            let above = self.ancestor[current] as usize;
            let (theirs, ours) = (self.label[above], self.label[current]);
            if self.semi[theirs as usize] < self.semi[ours as usize] {
                self.label[current] = theirs;
            }
            self.ancestor[current] = self.ancestor[above];
        }
        self.label[vertex as usize]
    }
}

/// Post-order traversal of the dominator tree to accumulate retained sizes.
fn compute_retained_sizes_controlled(
    graph: &ObjectGraph,
    children: &HashMap<ObjectId, Vec<ObjectId>>,
    observer: &dyn OperationObserver,
) -> CoreResult<HashMap<ObjectId, u64>> {
    let mut sizes: HashMap<ObjectId, u64> = HashMap::new();

    // Iterative post-order using an explicit stack.
    // Start from VIRTUAL_ROOT_ID so we visit the whole tree.
    let mut stack: Vec<(ObjectId, bool)> = vec![(VIRTUAL_ROOT_ID, false)];

    let mut traversal_count = 0usize;
    while let Some((id, visited)) = stack.pop() {
        if traversal_count.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        traversal_count += 1;
        if visited {
            let shallow = graph.objects.get(&id).map(|o| o.shallow_size).unwrap_or(0);
            let child_sum: u64 = children
                .get(&id)
                .map(|kids| {
                    kids.iter()
                        .map(|c| sizes.get(c).copied().unwrap_or(0))
                        .sum()
                })
                .unwrap_or(0);
            sizes.insert(id, shallow + child_sum);
        } else {
            stack.push((id, true));
            if let Some(kids) = children.get(&id) {
                for &child in kids {
                    stack.push((child, false));
                }
            }
        }
    }

    Ok(sizes)
}

impl DominatorTree {
    /// Returns the immediate dominator of the given object, or `None` if
    /// the object is not in the tree or is the virtual root.
    pub fn immediate_dominator(&self, id: ObjectId) -> Option<ObjectId> {
        self.immediate_dominators.get(&id).copied()
    }

    /// Returns the list of objects immediately dominated by the given object.
    pub fn dominated_by(&self, id: ObjectId) -> &[ObjectId] {
        self.dominated_children
            .get(&id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Returns the retained size of the given object (sum of shallow sizes
    /// in its dominated subtree, including itself).
    pub fn retained_size(&self, id: ObjectId) -> u64 {
        self.retained_sizes.get(&id).copied().unwrap_or(0)
    }

    /// Returns the number of objects in the dominator tree
    /// (excluding the virtual root).
    pub fn node_count(&self) -> usize {
        self.immediate_dominators.len()
    }

    /// Returns the N largest objects that no other object dominates, sorted
    /// by retained size, descending.
    pub fn top_level(&self, n: usize) -> Vec<(ObjectId, u64)> {
        let mut entries: Vec<(ObjectId, u64)> = self
            .dominated_by(VIRTUAL_ROOT_ID)
            .iter()
            .map(|&id| (id, self.retained_size(id)))
            .collect();
        entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        entries.truncate(n);
        entries
    }

    /// Returns the top N objects by retained size, sorted descending.
    pub fn top_retained(&self, n: usize) -> Vec<(ObjectId, u64)> {
        let mut entries: Vec<(ObjectId, u64)> = self
            .retained_sizes
            .iter()
            .filter(|(&id, _)| id != VIRTUAL_ROOT_ID)
            .map(|(&id, &size)| (id, size))
            .collect();
        entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        entries.truncate(n);
        entries
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use crate::hprof::{GcRoot, GcRootType, HeapObject, ObjectKind};
    use crate::{OperationObserver, OperationProgressSnapshot};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CancellingObserver {
        cancel_on_check: usize,
        checks: AtomicUsize,
    }

    impl OperationObserver for CancellingObserver {
        fn progress(&self, _event: OperationProgressSnapshot) {}

        fn is_cancelled(&self) -> bool {
            self.checks.fetch_add(1, Ordering::AcqRel) + 1 >= self.cancel_on_check
        }
    }

    /// Helper: build a programmatic ObjectGraph from a compact description.
    fn make_graph(
        objects: &[(ObjectId, u64, &[ObjectId])],
        gc_root_ids: &[ObjectId],
    ) -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        for &(id, shallow_size, refs) in objects {
            graph.objects.insert(
                id,
                HeapObject {
                    id,
                    class_id: 0x100,
                    shallow_size,
                    references: refs.to_vec(),
                    field_data: Vec::new(),
                    kind: ObjectKind::Instance,
                },
            );
        }
        for &id in gc_root_ids {
            graph.gc_roots.push(GcRoot {
                object_id: id,
                root_type: GcRootType::StickyClass,
            });
        }
        graph
    }

    /// The same answer from an independent implementation.
    fn petgraph_dominators(edges: &Edges) -> Vec<u32> {
        use petgraph::graph::{DiGraph, NodeIndex};
        let mut graph: DiGraph<(), ()> = DiGraph::new();
        for _ in 0..edges.node_count() {
            graph.add_node(());
        }
        for node in 0..edges.node_count() as u32 {
            for &target in edges.of(node) {
                graph.add_edge(NodeIndex::from(node), NodeIndex::from(target), ());
            }
        }
        let found = petgraph::algo::dominators::simple_fast(&graph, NodeIndex::from(0));
        (0..edges.node_count() as u32)
            .map(|node| {
                found
                    .immediate_dominator(NodeIndex::from(node))
                    .map_or(NONE, |dominator| dominator.index() as u32)
            })
            .collect()
    }

    #[test]
    fn dominators_equal_petgraph_on_random_graphs() {
        // xorshift, so that a failure can be repeated
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = move |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % below
        };
        for round in 0..3000 {
            let nodes = 1 + random(if round % 10 == 0 { 400 } else { 12 });
            let density = 1 + random(4);
            // Mostly short forward edges give deep trees, the rest gives cycles.
            let near = random(2) == 0;
            let mut edges = Edges::with_capacity(nodes as usize);
            for node in 0..nodes {
                for _ in 0..random(density + 1) {
                    let target = if near && random(8) != 0 {
                        (node + 1 + random(3)) % nodes
                    } else {
                        random(nodes)
                    };
                    edges.targets.push(target as u32);
                }
                edges.end_node();
            }
            let ours = immediate_dominators_of(&edges, &NoopOperationObserver).unwrap();
            assert_eq!(ours, petgraph_dominators(&edges), "round {round}");
        }
    }

    /// Quadratic methods need hours for these, so a regression cannot pass unseen.
    #[test]
    fn long_chains_take_linear_time() {
        const LENGTH: u32 = 300_000;
        // Singly linked, doubly linked, and doubly linked with a tail pointer.
        for shape in 0..3 {
            let mut edges = Edges::with_capacity(LENGTH as usize);
            for node in 0..LENGTH {
                if node + 1 < LENGTH {
                    edges.targets.push(node + 1);
                }
                if shape > 0 && node > 0 {
                    edges.targets.push(node - 1);
                }
                if shape == 2 && node == 0 {
                    edges.targets.push(LENGTH - 1);
                }
                edges.end_node();
            }
            let found = immediate_dominators_of(&edges, &NoopOperationObserver).unwrap();
            let expected = |node: u32| if shape == 2 { 0 } else { node - 1 };
            assert!((1..LENGTH).all(|node| found[node as usize] == expected(node)));
        }
    }

    // -- test_empty_graph ---------------------------------------------------
    #[test]
    fn test_empty_graph() {
        let graph = ObjectGraph::new(8);
        let tree = build_dominator_tree(&graph);
        assert_eq!(tree.node_count(), 0);
        assert!(tree.top_retained(10).is_empty());
    }

    #[test]
    fn cancellation_stops_dominator_construction_before_success_payload() {
        let objects = (1..=4096)
            .map(|id| {
                let references = if id < 4096 { vec![id + 1] } else { Vec::new() };
                (id, 1, references)
            })
            .collect::<Vec<_>>();
        let compact = objects
            .iter()
            .map(|(id, size, refs)| (*id, *size, refs.as_slice()))
            .collect::<Vec<_>>();
        let graph = make_graph(&compact, &[1]);
        let observer = CancellingObserver {
            cancel_on_check: 2,
            checks: AtomicUsize::new(0),
        };

        let error = build_dominator_tree_controlled(&graph, &observer)
            .expect_err("cancelled dominator construction must not return a tree");

        assert!(matches!(error, crate::CoreError::OperationCancelled));
        assert_eq!(observer.checks.load(Ordering::Acquire), 2);
    }

    // -- test_dominator_tree_linear_chain -----------------------------------
    #[test]
    fn test_dominator_tree_linear_chain() {
        // Root → A → B → C
        let graph = make_graph(&[(1, 10, &[2]), (2, 20, &[3]), (3, 30, &[])], &[1]);
        let tree = build_dominator_tree(&graph);

        assert_eq!(tree.node_count(), 3);
        assert_eq!(tree.immediate_dominator(1), Some(VIRTUAL_ROOT_ID));
        assert_eq!(tree.immediate_dominator(2), Some(1));
        assert_eq!(tree.immediate_dominator(3), Some(2));

        // Retained sizes: C=30, B=20+30=50, A=10+50=60
        assert_eq!(tree.retained_size(3), 30);
        assert_eq!(tree.retained_size(2), 50);
        assert_eq!(tree.retained_size(1), 60);
    }

    // -- test_retained_sizes ------------------------------------------------
    #[test]
    fn test_retained_sizes() {
        // Root → A; A → B, A → C; B → D
        let graph = make_graph(
            &[(1, 10, &[2, 3]), (2, 20, &[4]), (3, 30, &[]), (4, 40, &[])],
            &[1],
        );
        let tree = build_dominator_tree(&graph);

        assert_eq!(tree.retained_size(4), 40);
        assert_eq!(tree.retained_size(2), 60); // 20 + 40
        assert_eq!(tree.retained_size(3), 30);
        assert_eq!(tree.retained_size(1), 100); // 10 + 60 + 30
    }

    // -- test_top_retained --------------------------------------------------
    #[test]
    fn test_top_retained() {
        let graph = make_graph(
            &[(1, 10, &[2, 3]), (2, 20, &[4]), (3, 30, &[]), (4, 40, &[])],
            &[1],
        );
        let tree = build_dominator_tree(&graph);
        let top2 = tree.top_retained(2);
        assert_eq!(top2.len(), 2);
        // A(100), B(60) are the two largest
        assert_eq!(top2[0], (1, 100));
        assert_eq!(top2[1], (2, 60));
    }

    // -- test_diamond_graph -------------------------------------------------
    #[test]
    fn test_diamond_graph() {
        // Root → A; A → B, A → C; B → D, C → D
        // D's immediate dominator should be A (reachable through both B and C).
        let graph = make_graph(
            &[(1, 10, &[2, 3]), (2, 20, &[4]), (3, 30, &[4]), (4, 40, &[])],
            &[1],
        );
        let tree = build_dominator_tree(&graph);

        assert_eq!(tree.immediate_dominator(4), Some(1));
        // D is dominated by A, not B or C.
        assert!(tree.dominated_by(2).is_empty() || !tree.dominated_by(2).contains(&4));
        assert!(tree.dominated_by(3).is_empty() || !tree.dominated_by(3).contains(&4));
        assert!(tree.dominated_by(1).contains(&4));
    }

    // -- test_gc_root_not_in_objects ----------------------------------------
    #[test]
    fn test_gc_root_not_in_objects() {
        // GC root 0x9999 has no HeapObject — should be silently skipped.
        // Only object 1 is a real GC root.
        let graph = make_graph(&[(1, 10, &[2]), (2, 20, &[])], &[0x9999, 1]);
        let tree = build_dominator_tree(&graph);

        assert_eq!(tree.node_count(), 2);
        assert_eq!(tree.immediate_dominator(1), Some(VIRTUAL_ROOT_ID));
        assert_eq!(tree.immediate_dominator(2), Some(1));
    }

    // -- test_unreachable_objects -------------------------------------------
    #[test]
    fn test_unreachable_objects() {
        // Object 3 is in the objects map but unreachable — should not appear
        // in the dominator tree.
        let graph = make_graph(&[(1, 10, &[2]), (2, 20, &[]), (3, 30, &[])], &[1]);
        let tree = build_dominator_tree(&graph);

        assert_eq!(tree.node_count(), 2);
        assert_eq!(tree.immediate_dominator(3), None);
        assert_eq!(tree.retained_size(3), 0);
    }

    // -- test_duplicate_gc_roots --------------------------------------------
    #[test]
    fn test_duplicate_gc_roots() {
        // Same GC root listed twice — should not cause duplicate edges or double-counting.
        let graph = make_graph(&[(1, 10, &[])], &[1, 1]);
        let tree = build_dominator_tree(&graph);

        assert_eq!(tree.node_count(), 1);
        assert_eq!(tree.retained_size(1), 10);
    }

    // -- test_with_parsed_fixture -------------------------------------------
    #[test]
    fn test_with_parsed_fixture() {
        let data = crate::test_fixtures::build_simple_fixture();
        let obj_graph = crate::hprof::parse_hprof(&data).expect("parse should succeed");
        let tree = build_dominator_tree(&obj_graph);

        assert_eq!(tree.node_count(), obj_graph.objects.len());
        assert!(tree.node_count() > 0);
    }

    // -- test_multiple_gc_roots ---------------------------------------------
    #[test]
    fn test_multiple_gc_roots() {
        // Two independent GC roots each owning a sub-tree.
        let graph = make_graph(
            &[(1, 10, &[3]), (2, 20, &[4]), (3, 30, &[]), (4, 40, &[])],
            &[1, 2],
        );
        let tree = build_dominator_tree(&graph);

        assert_eq!(tree.node_count(), 4);
        assert_eq!(tree.immediate_dominator(1), Some(VIRTUAL_ROOT_ID));
        assert_eq!(tree.immediate_dominator(2), Some(VIRTUAL_ROOT_ID));
        assert_eq!(tree.immediate_dominator(3), Some(1));
        assert_eq!(tree.immediate_dominator(4), Some(2));

        assert_eq!(tree.retained_size(1), 40); // 10 + 30
        assert_eq!(tree.retained_size(2), 60); // 20 + 40
    }
}
