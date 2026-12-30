use crate::snapshot::column::{Column, Stored};
use crate::snapshot::Snapshot;
use std::cmp::Reverse;
use std::time::Instant;

use crate::errors::{CoreError, CoreResult};
use crate::hprof::ObjectId;
use crate::operation::{self, OperationObserver, OperationPhase};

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
#[derive(Debug, Clone, Default)]
pub struct DominatorTree {
    /// The objects of the graph, ascending. Node 0 is the virtual super-root
    /// and node `i + 1` is `ids[i]`. The graph's own array where it can be.
    ids: Column<ObjectId>,

    /// Immediate dominator of each node, [`NONE`] for node 0 and for objects
    /// no GC root leads to.
    dominators: Column<u32>,

    /// What node `i` immediately dominates is
    /// `children[starts[i]..starts[i + 1]]`.
    starts: Column<u32>,
    children: Column<u32>,

    /// Retained size of each node: its shallow size and that of all it
    /// dominates. Node 0 holds the total.
    retained_sizes: Column<u64>,
}

/// Build a dominator tree from the given object graph.
///
/// 1. Creates a virtual super-root connected to all GC-root object IDs that
///    exist in `graph.objects`.
/// 2. Numbers the objects and lists their references in flat arrays.
/// 3. Runs Lengauer-Tarjan from the virtual root.
/// 4. Computes retained sizes via post-order traversal.
pub fn build_dominator_tree(graph: &impl Snapshot) -> DominatorTree {
    // Also under `cancellable`: the callers have no way to take "cancelled".
    build_dominator_tree_controlled(graph, &operation::Unstoppable)
        .expect("this observer cannot cancel dominator construction")
}

/// Build a dominator tree with bounded cooperative cancellation checkpoints.
pub fn build_dominator_tree_controlled(
    graph: &impl Snapshot,
    observer: &dyn OperationObserver,
) -> CoreResult<DominatorTree> {
    ensure_not_cancelled(observer)?;
    // -- 1. Number the objects ----------------------------------------------
    // In address order, so node `number + 1` is the object with that number.
    let ids = graph.object_ids().0;
    let node_of = |id| graph.number_of(id).expect("a root is an object") + 1;

    let started = Instant::now();
    let step = |done| {
        operation::report_step(
            observer,
            OperationPhase::ComputingDominators,
            started,
            done,
            4,
        )
    };
    step(0);

    // -- 2. Run dominators, over the roots and the graph's own references ---
    let heap = HeapEdges {
        heap: graph,
        roots: graph.root_object_ids().map(node_of).collect(),
        nodes: ids.len() + 1,
    };
    let dominators = immediate_dominators_of(heap, observer)?;

    step(1);

    // -- 4. The tree, from each node to what it dominates -------------------
    // Counted first, so that `starts[i]` is where node `i`'s list ends, then
    // filled from the back, which leaves it where the list starts.
    let mut starts = vec![0u32; dominators.len() + 1];
    for &dominator in dominators.iter().filter(|&&d| d != NONE) {
        starts[dominator as usize] += 1;
    }
    for node in 1..starts.len() {
        starts[node] += starts[node - 1];
    }
    let mut tree = vec![0u32; starts[dominators.len()] as usize];
    for (node, &dominator) in dominators.iter().enumerate().rev() {
        if node.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        if dominator != NONE {
            let start = &mut starts[dominator as usize];
            *start -= 1;
            tree[*start as usize] = node as u32;
        }
    }

    step(2);

    // -- 5. Retained sizes, children before their dominator -----------------
    let mut order = Vec::with_capacity(tree.len() + 1);
    order.push(0u32);
    let mut next = 0;
    while let Some(&node) = order.get(next) {
        if next.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        next += 1;
        let node = node as usize;
        order.extend_from_slice(&tree[starts[node] as usize..starts[node + 1] as usize]);
    }
    let mut retained_sizes = vec![0u64; dominators.len()];
    for (done, &node) in order.iter().skip(1).rev().enumerate() {
        if done.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        let node = node as usize;
        // By number: finding the object by address would read `ids` back.
        retained_sizes[node] += graph.shallow_size(node as u32 - 1);
        let size = retained_sizes[node];
        retained_sizes[dominators[node] as usize] += size;
    }
    drop(order);

    step(3);

    // -- 6. Each list largest first, equals in address order ----------------
    for (done, pair) in starts.windows(2).enumerate() {
        if done.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        tree[pair[0] as usize..pair[1] as usize]
            .sort_unstable_by_key(|&node| (Reverse(retained_sizes[node as usize]), node));
    }

    step(4);

    Ok(DominatorTree {
        ids,
        dominators: dominators.into(),
        starts: starts.into(),
        children: tree.into(),
        retained_sizes: retained_sizes.into(),
    })
}

const NONE: u32 = u32::MAX;

/// The graph whose dominators are wanted: nodes `0..node_count()`.
trait Edges {
    fn node_count(&self) -> usize;

    /// The `at`-th place in `node`'s list of targets: `None` past the last
    /// one, `Some(None)` for a place that holds no edge.
    fn slot(&self, node: u32, at: u32) -> Option<Option<u32>>;

    fn of(&self, node: u32) -> impl Iterator<Item = u32> + '_ {
        (0..).map_while(move |at| self.slot(node, at)).flatten()
    }
}

/// A heap under a virtual super-root: node 0 leads to the roots, and node
/// `number + 1` to what that object references.
struct HeapEdges<'a, S> {
    heap: &'a S,
    roots: Vec<u32>,
    nodes: usize,
}

impl<S: Snapshot> Edges for HeapEdges<'_, S> {
    fn node_count(&self) -> usize {
        self.nodes
    }

    fn slot(&self, node: u32, at: u32) -> Option<Option<u32>> {
        match node.checked_sub(1) {
            None => self.roots.get(at as usize).map(|&root| Some(root)),
            Some(number) => {
                let target = self.heap.outgoing_slot(number, at)?;
                Some(target.map(|number| number + 1))
            }
        }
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
    edges: impl Edges,
    observer: &dyn OperationObserver,
) -> CoreResult<Vec<u32>> {
    // Depth-first numbering. From here on a vertex is its number, so an
    // ancestor is always smaller than its descendants.
    let mut number = vec![NONE; edges.node_count()];
    let mut node_at = vec![0u32];
    let mut parent = vec![NONE];
    let mut stack = vec![(0u32, 0u32)];
    number[0] = 0;
    while let Some((node, next)) = stack.last_mut() {
        let Some(slot) = edges.slot(*node, *next) else {
            stack.pop();
            continue;
        };
        *next += 1;
        let Some(target) = slot else {
            continue;
        };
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

    // Incoming edges between the reached vertices: counted first, so that
    // `starts[v]` is where the list of `v` ends, then filled from the back.
    let mut starts = vec![0u32; count + 1];
    for &node in &node_at {
        for target in edges.of(node) {
            starts[number[target as usize] as usize] += 1;
        }
    }
    for vertex in 1..=count {
        starts[vertex] += starts[vertex - 1];
    }
    let mut sources = vec![0u32; starts[count] as usize];
    for (vertex, &node) in node_at.iter().enumerate().rev() {
        for target in edges.of(node) {
            let start = &mut starts[number[target as usize] as usize];
            *start -= 1;
            sources[*start as usize] = vertex as u32;
        }
    }
    // Freed before the arrays below are made, to keep the peak low.
    let node_count = edges.node_count();
    drop(edges);
    drop(number);

    let mut forest = Forest {
        semi: (0..count as u32).collect(),
        label: (0..count as u32).collect(),
        ancestor: parent,
        linked: count as u32,
        path: Vec::new(),
    };
    // One array for two things. It holds the vertices waiting under their
    // semidominator, as linked lists: `dominator[v]` is the first of the list
    // of `v` until `v` is processed and empties it, then the next one in the
    // list that `v` itself is in, and once `v` is taken from that list, the
    // dominator of `v`.
    let mut dominator = vec![NONE; count];

    for vertex in (1..count).rev() {
        if vertex.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        let mut ready = std::mem::replace(&mut dominator[vertex], NONE);
        while ready != NONE {
            let next = dominator[ready as usize];
            let best = forest.lowest(ready);
            dominator[ready as usize] = if forest.semi[best as usize] < forest.semi[ready as usize]
            {
                best // its dominator is the same, and is known later
            } else {
                vertex as u32
            };
            ready = next;
        }
        for &source in &sources[starts[vertex] as usize..starts[vertex + 1] as usize] {
            let best = forest.lowest(source);
            forest.semi[vertex] = forest.semi[vertex].min(forest.semi[best as usize]);
        }
        let semi = forest.semi[vertex] as usize;
        dominator[vertex] = dominator[semi];
        dominator[semi] = vertex as u32;
        forest.linked = vertex as u32;
    }
    // Vertex 0 dominates what still waits under it.
    let mut ready = dominator[0];
    while ready != NONE {
        ready = std::mem::replace(&mut dominator[ready as usize], 0);
    }
    dominator[0] = 0;
    let Forest { semi, .. } = forest;
    drop((sources, starts));
    for vertex in 1..count {
        if dominator[vertex] != semi[vertex] {
            dominator[vertex] = dominator[dominator[vertex] as usize];
        }
    }
    drop(semi);

    let mut result = vec![NONE; node_count];
    for vertex in 1..count {
        result[node_at[vertex] as usize] = node_at[dominator[vertex] as usize];
    }
    Ok(result)
}

/// The part of the depth-first tree that is already processed.
struct Forest {
    semi: Vec<u32>,
    label: Vec<u32>,
    /// The parent in the depth-first tree, until [`Forest::lowest`] shortens
    /// the way up.
    ancestor: Vec<u32>,
    /// Vertices from this number on are processed, and so joined to their
    /// parent. Every other one is the root of its tree.
    linked: u32,
    path: Vec<u32>,
}

impl Forest {
    /// The vertex with the lowest semidominator on the way from `vertex` up to
    /// the root of its tree, without that root. Shortens the way it took.
    fn lowest(&mut self, vertex: u32) -> u32 {
        if vertex < self.linked {
            return self.label[vertex as usize];
        }
        let mut current = vertex;
        loop {
            let above = self.ancestor[current as usize];
            if above < self.linked {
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

impl DominatorTree {
    /// Every array, in the order the index holds them.
    pub(crate) fn columns(&self) -> [&dyn Stored; 5] {
        [
            &self.ids,
            &self.dominators,
            &self.starts,
            &self.children,
            &self.retained_sizes,
        ]
    }

    /// [`Self::columns`], to map them from an index.
    pub(crate) fn columns_mut(&mut self) -> [&mut dyn Stored; 5] {
        [
            &mut self.ids,
            &mut self.dominators,
            &mut self.starts,
            &mut self.children,
            &mut self.retained_sizes,
        ]
    }

    /// Whether mapped arrays fit together, so that no lookup reaches outside.
    pub(crate) fn is_consistent(&self) -> bool {
        let nodes = self.ids.len() + 1;
        self.dominators.len() == nodes
            && self.retained_sizes.len() == nodes
            && self.starts.len() == nodes + 1
            && self.starts.windows(2).all(|pair| pair[0] <= pair[1])
            && self.starts.last() == Some(&(self.children.len() as u32))
            && self
                .dominators
                .iter()
                .all(|&node| node == NONE || (node as usize) < nodes)
            && self
                .children
                .iter()
                .all(|&node| node != 0 && (node as usize) < nodes)
    }

    fn node(&self, id: ObjectId) -> Option<usize> {
        if id == VIRTUAL_ROOT_ID {
            return Some(0);
        }
        self.ids.binary_search(&id).ok().map(|index| index + 1)
    }

    /// Returns the immediate dominator of the given object, or `None` if
    /// the object is not in the tree or is the virtual root.
    pub fn immediate_dominator(&self, id: ObjectId) -> Option<ObjectId> {
        match self.dominators[self.node(id)?] {
            NONE => None,
            0 => Some(VIRTUAL_ROOT_ID),
            node => Some(self.ids[node as usize - 1]),
        }
    }

    /// Returns the list of objects immediately dominated by the given object,
    /// largest retained size first, equal sizes in address order.
    pub fn dominated_by(
        &self,
        id: ObjectId,
    ) -> impl DoubleEndedIterator<Item = ObjectId> + ExactSizeIterator + '_ {
        let nodes: &[u32] = self.node(id).map_or(&[], |node| {
            &self.children[self.starts[node] as usize..self.starts[node + 1] as usize]
        });
        nodes.iter().map(|&node| self.ids[node as usize - 1])
    }

    /// [`Self::dominated_by`] by node, so that a walk over the whole tree
    /// searches for no id. Node 0 is the virtual root and node `i + 1` is
    /// object number `i` of the graph the tree was built from.
    pub(crate) fn children(&self, node: u32) -> &[u32] {
        let node = node as usize;
        &self.children[self.starts[node] as usize..self.starts[node + 1] as usize]
    }

    /// Returns the retained size of the given object (sum of shallow sizes
    /// in its dominated subtree, including itself).
    pub fn retained_size(&self, id: ObjectId) -> u64 {
        self.node(id).map_or(0, |node| self.retained_sizes[node])
    }

    /// [`Self::retained_size`] of every object, by object number.
    pub(crate) fn retained_sizes_by_number(&self) -> &[u64] {
        self.retained_sizes.get(1..).unwrap_or_default()
    }

    /// For each of `group_count` groups of objects, the sum of the retained
    /// sizes of the members that no other member of the group dominates: the
    /// group retains at least that. `groups_of` takes an object number and
    /// gives the groups the object is in: none, one or two different ones.
    pub(crate) fn min_retained_sizes(
        &self,
        group_count: usize,
        groups_of: impl Fn(u32) -> [Option<usize>; 2],
    ) -> Vec<u64> {
        let mut sizes = vec![0; group_count];
        // The members of each group on the path from the root.
        let mut above = vec![0u32; group_count];
        let children = |node: usize| self.starts[node]..self.starts[node + 1];
        // The path, each node with its children still to visit. Not recursion:
        // the tree can be as deep as the heap.
        let mut path = vec![(0, children(0))];
        while let Some((node, rest)) = path.last_mut() {
            if operation::stop_asked() {
                break;
            }
            let node = *node;
            if let Some(at) = rest.next() {
                let child = self.children[at as usize] as usize;
                for group in groups_of(child as u32 - 1).into_iter().flatten() {
                    if above[group] == 0 {
                        sizes[group] += self.retained_sizes[child];
                    }
                    above[group] += 1;
                }
                path.push((child, children(child)));
            } else {
                path.pop();
                if let Some(number) = node.checked_sub(1) {
                    for group in groups_of(number as u32).into_iter().flatten() {
                        above[group] -= 1;
                    }
                }
            }
        }
        sizes
    }

    /// Returns the number of objects in the dominator tree
    /// (excluding the virtual root).
    pub fn node_count(&self) -> usize {
        self.children.len()
    }

    /// Returns the N largest objects that no other object dominates, sorted
    /// by retained size, descending.
    pub fn top_level(&self, n: usize) -> Vec<(ObjectId, u64)> {
        self.dominated_by(VIRTUAL_ROOT_ID)
            .take(n)
            .map(|id| (id, self.retained_size(id)))
            .collect()
    }

    /// Returns the top N objects by retained size, sorted descending.
    pub fn top_retained(&self, n: usize) -> Vec<(ObjectId, u64)> {
        let mut entries: Vec<(ObjectId, u64)> = self.retained().collect();
        entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        entries.truncate(n);
        entries
    }

    /// Every object the tree holds with its retained size, in address order.
    pub(crate) fn retained(&self) -> impl Iterator<Item = (ObjectId, u64)> + '_ {
        self.ids
            .iter()
            .enumerate()
            .filter(|&(index, _)| self.dominators[index + 1] != NONE)
            .map(|(index, &id)| (id, self.retained_sizes[index + 1]))
    }

    /// [`Self::retained`], with whether the object dominates no other.
    pub(crate) fn retained_leaves(&self) -> impl Iterator<Item = (ObjectId, u64, bool)> + '_ {
        self.ids
            .iter()
            .enumerate()
            .filter(|&(index, _)| self.dominators[index + 1] != NONE)
            .map(|(index, &id)| {
                let leaf = self.starts[index + 1] == self.starts[index + 2];
                (id, self.retained_sizes[index + 1], leaf)
            })
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use crate::hprof::ObjectGraph;
    use crate::hprof::{GcRoot, GcRootType, HeapObject, ObjectKind};
    use crate::operation::NoopOperationObserver;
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

    /// Outgoing edges of nodes `0..n` in two flat arrays.
    struct Flat {
        /// The edges of node `i` are `targets[starts[i]..starts[i + 1]]`.
        starts: Vec<u32>,
        targets: Vec<u32>,
    }

    impl Flat {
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
            self.starts.push(self.targets.len() as u32);
        }
    }

    impl Edges for Flat {
        fn node_count(&self) -> usize {
            self.starts.len() - 1
        }

        fn slot(&self, node: u32, at: u32) -> Option<Option<u32>> {
            let start = self.starts[node as usize] as usize;
            let targets = &self.targets[start..self.starts[node as usize + 1] as usize];
            targets.get(at as usize).map(|&target| Some(target))
        }
    }

    /// The same answer from an independent implementation.
    fn petgraph_dominators(edges: &Flat) -> Vec<u32> {
        use petgraph::graph::{DiGraph, NodeIndex};
        let mut graph: DiGraph<(), ()> = DiGraph::new();
        for _ in 0..edges.node_count() {
            graph.add_node(());
        }
        for node in 0..edges.node_count() as u32 {
            for target in edges.of(node) {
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
            let mut edges = Flat::with_capacity(nodes as usize);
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
            let expected = petgraph_dominators(&edges);
            let ours = immediate_dominators_of(edges, &NoopOperationObserver).unwrap();
            assert_eq!(ours, expected, "round {round}");
        }
    }

    /// Quadratic methods need hours for these, so a regression cannot pass unseen.
    #[test]
    fn long_chains_take_linear_time() {
        const LENGTH: u32 = 300_000;
        // Singly linked, doubly linked, and doubly linked with a tail pointer.
        for shape in 0..3 {
            let mut edges = Flat::with_capacity(LENGTH as usize);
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
            let found = immediate_dominators_of(edges, &NoopOperationObserver).unwrap();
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
    fn dominated_objects_come_largest_first() {
        let graph = make_graph(
            &[
                (1, 10, &[2, 3, 4]),
                (2, 10, &[]),
                (3, 30, &[]),
                (4, 30, &[]),
            ],
            &[1],
        );
        let tree = build_dominator_tree(&graph);
        assert_eq!(tree.dominated_by(1).collect::<Vec<_>>(), [3, 4, 2]);
    }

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
        assert!(tree.dominated_by(2).len() == 0 || !tree.dominated_by(2).any(|id| id == 4));
        assert!(tree.dominated_by(3).len() == 0 || !tree.dominated_by(3).any(|id| id == 4));
        assert!(tree.dominated_by(1).any(|id| id == 4));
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
