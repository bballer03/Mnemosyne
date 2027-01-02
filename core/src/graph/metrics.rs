use super::dominator::{DominatorTree, VIRTUAL_ROOT_ID};
use super::retained::retained_by_number;
use crate::hprof::{ClassId, GcRoot, GcRootType, ObjectGraph, ObjectId};
use crate::operation::{self, until_stopped};
use crate::snapshot::Snapshot;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Aggregated dominator tree information for reporting.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GraphMetrics {
    pub node_count: usize,
    pub edge_count: usize,
    pub dominators: Vec<DominatorNode>,
    /// Objects that no other object dominates, of which `dominators` lists
    /// only the largest. `None` without an object graph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dominator_root_count: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DominatorNode {
    pub name: String,
    #[serde(default)]
    pub class_name: String,
    #[serde(default)]
    pub object_id: String,
    pub dominates: usize,
    pub immediate_dominator: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retained_size: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub shallow_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistogramEntry {
    pub key: String,
    /// Explicit parent bucket for superclass grouping. Omitted unless the
    /// graph resolves a real parent and that parent is present in this result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_key: Option<String>,
    pub instance_count: u64,
    pub shallow_size: u64,
    pub retained_size: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistogramGroupBy {
    Class,
    Package,
    ClassLoader,
    Superclass,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistogramResult {
    pub group_by: HistogramGroupBy,
    pub entries: Vec<HistogramEntry>,
    pub total_instances: u64,
    pub total_shallow_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct UnreachableSet {
    pub total_count: u64,
    pub total_shallow_size: u64,
    pub by_class: Vec<UnreachableClassEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnreachableClassEntry {
    /// The class of the objects, which may be gone from the graph itself.
    #[serde(default)]
    pub class_id: ClassId,
    pub class_name: String,
    pub count: u64,
    pub shallow_size: u64,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

fn format_graph_object_id(object_id: ObjectId, id_size: u8) -> String {
    let width = usize::from(id_size) * 2;
    format!("0x{object_id:0width$X}")
}

pub fn build_histogram(graph: &impl Snapshot, group_by: HistogramGroupBy) -> HistogramResult {
    let mut entries_by_key: HashMap<String, HistogramEntry> = HashMap::new();
    let mut superclass_parents: HashMap<String, Option<String>> = HashMap::new();
    let mut total_instances = 0_u64;
    let mut total_shallow_size = 0_u64;

    // Classes that are still in the heap get a row even with no instances.
    for class_id in graph.classes().map(|class| class.class_obj_id) {
        if graph.object(class_id).is_some() {
            let key = resolve_histogram_key(graph, class_id, group_by);
            if group_by == HistogramGroupBy::Superclass {
                record_superclass_parent(&mut superclass_parents, graph, &key, class_id);
            }
            entries_by_key
                .entry(key.clone())
                .or_insert_with(|| empty_histogram_entry(key));
        }
    }

    // Counted by class first: a heap has few of them and many objects. By
    // number, so that only the class and size columns are read.
    let objects = graph.object_ids().0.len() as u32;
    let mut by_class: HashMap<ClassId, (u64, u64)> = HashMap::new();
    for number in until_stopped(0..objects) {
        let (instances, bytes) = by_class.entry(graph.class_of(number)).or_default();
        *instances += 1;
        *bytes += graph.shallow_size(number);
    }
    let mut key_of_class: HashMap<ClassId, String> = HashMap::new();
    for (class_id, (instances, bytes)) in by_class {
        let key = resolve_histogram_key(graph, class_id, group_by);

        if group_by == HistogramGroupBy::Superclass {
            record_superclass_parent(&mut superclass_parents, graph, &key, class_id);
        }

        let entry = entries_by_key
            .entry(key.clone())
            .or_insert_with(|| empty_histogram_entry(key.clone()));
        entry.instance_count += instances;
        entry.shallow_size += bytes;

        total_instances += instances;
        total_shallow_size += bytes;
        key_of_class.insert(class_id, key);
    }

    let mut entries: Vec<HistogramEntry> = entries_by_key.into_values().collect();
    let group_by_key: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(group, entry)| (entry.key.as_str(), group))
        .collect();
    let group_of_class: HashMap<ClassId, usize> = key_of_class
        .iter()
        .map(|(&class_id, key)| (class_id, group_by_key[key.as_str()]))
        .collect();
    let groups = (0..objects).map(|number| group_of_class.get(&graph.class_of(number)).copied());
    let retained = retained_by_number(graph, entries.len(), groups);
    for (entry, retained_size) in entries.iter_mut().zip(retained) {
        entry.retained_size = retained_size;
    }
    if group_by == HistogramGroupBy::Superclass {
        let returned_keys: HashSet<String> =
            entries.iter().map(|entry| entry.key.clone()).collect();
        for entry in &mut entries {
            entry.parent_key = superclass_parents
                .remove(&entry.key)
                .flatten()
                .filter(|parent| parent != &entry.key && returned_keys.contains(parent.as_str()));
        }

        if histogram_parent_links_have_cycle(&entries) {
            for entry in &mut entries {
                entry.parent_key = None;
            }
        }
    }
    entries.sort_by(|a, b| {
        b.retained_size
            .cmp(&a.retained_size)
            .then_with(|| b.shallow_size.cmp(&a.shallow_size))
            .then_with(|| a.key.cmp(&b.key))
    });

    HistogramResult {
        group_by,
        entries,
        total_instances,
        total_shallow_size,
    }
}

/// Retained size of all instances of the classes `matches` accepts by name, and
/// those names, sorted: what would become unreachable without any of them.
pub(crate) fn retained_size_of_classes(
    graph: &impl Snapshot,
    matches: impl Fn(&str) -> bool,
) -> (u64, Vec<String>) {
    let mut names = Vec::new();
    let mut matched: HashMap<ClassId, bool> = HashMap::new();
    let objects = graph.object_ids().0.len() as u32;
    let groups = (0..objects).map(|number| {
        let class_id = graph.class_of(number);
        let member = *matched.entry(class_id).or_insert_with(|| {
            let name = resolve_histogram_key(graph, class_id, HistogramGroupBy::Class);
            let member = matches(&name);
            if member {
                names.push(name);
            }
            member
        });
        member.then_some(0)
    });
    let retained = retained_by_number(graph, 1, groups)[0];
    names.sort();
    names.dedup();
    (retained, names)
}

/// Deal with the objects no GC root leads to, and record them in
/// `graph.unreachable`. By default they are removed, so no later result counts
/// them. With `keep`, enough of them become roots that all are reachable.
pub(crate) fn handle_unreachable(graph: &mut ObjectGraph, keep: bool) {
    let mut reachable = vec![false; graph.objects.len()];
    let live = graph.root_object_ids().into_iter();
    mark(
        graph,
        live.filter_map(|id| graph.number_of(id)),
        &mut reachable,
    );
    if operation::stop_asked() {
        // A walk cut short would list nearly every object as unreachable. The
        // caller drops the graph.
        return;
    }
    // In address order, as the objects are.
    let unreachable: Vec<ObjectId> = graph
        .objects
        .keys()
        .zip(&reachable)
        .filter_map(|(&id, &reached)| (!reached).then_some(id))
        .collect();
    graph.unreachable = summarize_objects(graph, &unreachable);

    if !keep {
        graph.objects.remove_all(&unreachable);
        for id in &unreachable {
            // Nothing left needs it: an object keeps its class and superclasses.
            graph.classes.remove(id);
        }
        return;
    }
    let ids = graph.object_ids();
    for number in unreachable_roots(graph, reachable) {
        let object_id = ids.0[number as usize];
        graph.gc_roots.push(GcRoot {
            object_id,
            root_type: GcRootType::Unreachable,
        });
    }
}

fn mark(graph: &impl Snapshot, from: impl IntoIterator<Item = u32>, reached: &mut [bool]) {
    let mut queue: Vec<u32> = from.into_iter().collect();
    queue.retain(|&number| !std::mem::replace(&mut reached[number as usize], true));
    let mut walked = 0_usize;
    while let Some(number) = queue.pop() {
        walked += 1;
        if walked.is_multiple_of(65_536) && operation::stop_asked() {
            return;
        }
        for target in graph.outgoing_numbers(number) {
            if !std::mem::replace(&mut reached[target as usize], true) {
                queue.push(target);
            }
        }
    }
}

/// The objects to make roots, so that they lead to everything `reached` does not
/// hold yet. Most garbage hangs from an object that nothing references. In a cycle
/// any object would do, but the choice decides who dominates whom, so it is MAT's.
/// The rules were found by asking MAT about small dumps (row P1-82): each rule goes
/// over what is left in address order, and what a new root leads to is left out.
/// A reference counts once, and one from an object to itself does not count.
fn unreachable_roots(graph: &impl Snapshot, mut reached: Vec<bool>) -> Vec<u32> {
    // How far the references out of an object can outnumber those into it.
    const MOST_SURPLUS: u32 = 7;

    let garbage: Vec<u32> = (0..reached.len() as u32)
        .filter(|&number| !reached[number as usize])
        .collect();
    let mut referrers = vec![0_u32; reached.len()];
    let mut last_referrer = vec![0_u32; reached.len()];
    let mut targets = Vec::new();
    for &number in &garbage {
        distinct_targets(graph, number, &mut targets);
        for &target in &targets {
            referrers[target as usize] += 1;
            last_referrer[target as usize] = number;
        }
    }

    let mut roots = Vec::new();
    let mut root_each = |reached: &mut Vec<bool>, rule: &dyn Fn(usize) -> bool| {
        for &number in &garbage {
            if !reached[number as usize] && rule(number as usize) {
                if operation::stop_asked() {
                    return;
                }
                roots.push(number);
                mark(graph, [number], reached);
            }
        }
    };
    // How many objects not yet reached each one references.
    let mut references = vec![0_u32; reached.len()];
    let mut count_references = |reached: &[bool], references: &mut [u32]| {
        if operation::stop_asked() {
            return;
        }
        for &number in &garbage {
            if !reached[number as usize] {
                distinct_targets(graph, number, &mut targets);
                targets.retain(|&target| !reached[target as usize]);
                references[number as usize] = targets.len() as u32;
            }
        }
    };

    root_each(&mut reached, &|at| referrers[at] == 0);
    // Two objects that only each other reference.
    root_each(&mut reached, &|at| {
        let other = last_referrer[at] as usize;
        referrers[at] == 1 && referrers[other] == 1 && last_referrer[other] as usize == at
    });
    for surplus in (0..=MOST_SURPLUS).rev() {
        count_references(&reached, &mut references);
        root_each(&mut reached, &|at| {
            referrers[at] >= 2
                && references[at]
                    .checked_sub(referrers[at])
                    .is_some_and(|more| more.min(MOST_SURPLUS) == surplus)
        });
    }
    count_references(&reached, &mut references);
    root_each(&mut reached, &|at| references[at] > 0);
    // Every object left is referenced from a cycle, and each cycle has a root now.
    debug_assert!(operation::stop_asked() || reached.iter().all(|&reached| reached));
    roots
}

/// What an object references, each once and without the object itself.
fn distinct_targets(graph: &impl Snapshot, number: u32, targets: &mut Vec<u32>) {
    targets.clear();
    targets.extend(graph.outgoing_numbers(number).filter(|&to| to != number));
    targets.sort_unstable();
    targets.dedup();
}

fn summarize_objects(graph: &impl Snapshot, ids: &[ObjectId]) -> UnreachableSet {
    // By class, not by name: two classes of one name are two entries.
    let mut grouped: HashMap<ClassId, UnreachableClassEntry> = HashMap::new();
    let mut total_shallow_size = 0_u64;

    for id in ids {
        let obj = graph.object(*id).expect("listed by the caller");
        let class_id = obj.class_id();
        let entry = grouped
            .entry(class_id)
            .or_insert_with(|| UnreachableClassEntry {
                class_id,
                class_name: graph
                    .class_name(class_id)
                    .unwrap_or("<unknown>")
                    .to_string(),
                count: 0,
                shallow_size: 0,
            });
        entry.count += 1;
        entry.shallow_size += obj.shallow_size();
        total_shallow_size += obj.shallow_size();
    }

    let mut by_class: Vec<UnreachableClassEntry> = grouped.into_values().collect();
    by_class.sort_by(|a, b| {
        b.shallow_size
            .cmp(&a.shallow_size)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.class_name.cmp(&b.class_name))
            .then_with(|| a.class_id.cmp(&b.class_id))
    });

    UnreachableSet {
        total_count: ids.len() as u64,
        total_shallow_size,
        by_class,
    }
}

/// A superclass bucket keeps a parent only if all its classes agree on it.
fn record_superclass_parent(
    parents: &mut HashMap<String, Option<String>>,
    graph: &impl Snapshot,
    key: &str,
    class_id: ClassId,
) {
    let candidate = resolve_superclass_parent_key(graph, class_id);
    parents
        .entry(key.to_string())
        .and_modify(|known| {
            if known != &candidate {
                *known = None;
            }
        })
        .or_insert(candidate);
}

fn empty_histogram_entry(key: String) -> HistogramEntry {
    HistogramEntry {
        key,
        parent_key: None,
        instance_count: 0,
        shallow_size: 0,
        retained_size: 0,
    }
}

/// The histogram row that instances of `class_id` belong to.
fn resolve_histogram_key(
    graph: &impl Snapshot,
    class_id: ClassId,
    group_by: HistogramGroupBy,
) -> String {
    match group_by {
        HistogramGroupBy::Class => graph
            .class_name(class_id)
            .unwrap_or("<unknown>")
            .to_string(),
        HistogramGroupBy::Package => {
            extract_package_name(graph.class_name(class_id).unwrap_or("<unknown>"))
        }
        HistogramGroupBy::ClassLoader => graph
            .class(class_id)
            .map(|class| resolve_class_loader_name(graph, class.class_loader_id))
            .unwrap_or_else(|| String::from("<unknown>")),
        HistogramGroupBy::Superclass => {
            if graph.class(class_id).is_some() {
                resolve_superclass_key(graph, class_id)
            } else {
                String::from("<unknown>")
            }
        }
    }
}

/// Default bound for `resolve_superclass_chain`'s ancestor walk, mirroring
/// `classloader::resolve_loader_chain`'s (M13) termination guard. Real JVM
/// class hierarchies are shallow even in deep framework stacks, so this cap
/// is generous headroom rather than a tight limit -- it exists purely as a
/// guard against adversarial or malformed HPROF data (a `super_class_id`
/// cycle), not because deep legitimate hierarchies are expected.
const MAX_SUPERCLASS_CHAIN_DEPTH: usize = 32;

/// Walks `ClassInfo.super_class_id` from `class_id`'s own superclass upward,
/// collecting ancestor `ClassId`s in ascending generation order (index 0 is
/// the immediate superclass). Does not include `class_id` itself. Stops at
/// the root (`super_class_id == 0`, i.e. `java.lang.Object` or unresolved),
/// at `max_depth` entries, or the moment a previously-visited class id would
/// be revisited (cycle guard) -- same bounded-walk-with-cycle-guard shape as
/// `classloader::resolve_loader_chain` (M13), applied to `super_class_id`
/// instead of a classloader's `parent` field.
fn resolve_superclass_chain(
    graph: &impl Snapshot,
    class_id: ClassId,
    max_depth: usize,
) -> Vec<ClassId> {
    let mut chain = Vec::new();
    let mut visited: HashSet<ClassId> = HashSet::new();
    visited.insert(class_id);

    let mut current = class_id;
    while chain.len() < max_depth {
        let Some(super_id) = graph.class(current).map(|c| c.super_class_id) else {
            break;
        };
        if super_id == 0 {
            // Reached the root: java.lang.Object (or an unresolved chain).
            break;
        }
        if !visited.insert(super_id) {
            // Cycle detected: this class id has already been visited in
            // this walk. Terminate rather than looping until max_depth.
            break;
        }
        chain.push(super_id);
        current = super_id;
    }

    chain
}

/// Grouping key for `HistogramGroupBy::Superclass`: the *immediate*
/// superclass of `class_id`, i.e. the nearest named ancestor level -- not
/// the root of the hierarchy. This aggregates sibling leaf classes that
/// share a common direct parent (MAT's stated use case: "many leaf classes
/// share a common ancestor worth aggregating"), while avoiding the
/// degenerate case where walking all the way to the universal root would
/// collapse almost every class in a heap into a single `java.lang.Object`
/// bucket. See the M15 Slice 15.B commit body for the full rationale.
///
/// Internally this still goes through the bounded, cycle-guarded
/// `resolve_superclass_chain` walk (rather than reading
/// `ClassInfo.super_class_id` directly) so a self-referential or cyclic
/// `super_class_id` chain in adversarial/malformed HPROF data can never
/// hang this lookup, and so a future deeper grouping mode (e.g. root
/// superclass) can reuse the same walk.
fn resolve_superclass_key(graph: &impl Snapshot, class_id: ClassId) -> String {
    let chain = resolve_superclass_chain(graph, class_id, MAX_SUPERCLASS_CHAIN_DEPTH);
    match chain.first() {
        Some(&super_id) => graph
            .class_name(super_id)
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("<class:{super_id}>")),
        None => String::from("<java.lang.Object>"),
    }
}

fn resolve_superclass_parent_key(graph: &impl Snapshot, class_id: ClassId) -> Option<String> {
    let super_id = resolve_superclass_chain(graph, class_id, MAX_SUPERCLASS_CHAIN_DEPTH)
        .first()
        .copied()?;
    graph
        .class(super_id)
        .is_some()
        .then(|| resolve_superclass_key(graph, super_id))
}

fn histogram_parent_links_have_cycle(entries: &[HistogramEntry]) -> bool {
    let parent_by_key: HashMap<&str, &str> = entries
        .iter()
        .filter_map(|entry| {
            entry
                .parent_key
                .as_deref()
                .map(|parent| (entry.key.as_str(), parent))
        })
        .collect();

    for entry in entries {
        let mut seen = HashSet::new();
        let mut current = entry.key.as_str();
        while let Some(parent) = parent_by_key.get(current).copied() {
            if !seen.insert(current) {
                return true;
            }
            current = parent;
        }
    }

    false
}

fn extract_package_name(class_name: &str) -> String {
    class_name
        .rmatch_indices(['.', '/'])
        .next()
        .map(|(idx, _)| class_name[..idx].to_string())
        .filter(|package| !package.is_empty())
        .unwrap_or_else(|| String::from("<default>"))
}

pub(crate) fn resolve_class_loader_name(
    graph: &impl Snapshot,
    class_loader_id: ObjectId,
) -> String {
    if class_loader_id == 0 {
        return String::from("<bootstrap>");
    }

    graph
        .object(class_loader_id)
        .and_then(|loader| graph.class_name(loader.class_id()))
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("<loader:{class_loader_id}>"))
}

/// Build `GraphMetrics` from a real dominator tree and object graph.
///
/// `dominators` holds the largest objects of the tree's top level, so no entry
/// is nested inside another and none has an immediate dominator.
pub fn build_graph_metrics_from_dominator(
    dom: &DominatorTree,
    graph: &impl Snapshot,
) -> GraphMetrics {
    let top = dom.top_level(12);
    let mut dominators = Vec::with_capacity(top.len());

    for &(obj_id, retained) in &top {
        let object = graph.object(obj_id);
        let class_name = object
            .and_then(|obj| graph.class_name(obj.class_id()))
            .unwrap_or("<unknown>")
            .to_string();
        let shallow_size = object.map(|obj| obj.shallow_size()).unwrap_or(0);

        let dominates = dom.dominated_by(obj_id).len();

        dominators.push(DominatorNode {
            name: class_name.clone(),
            class_name,
            object_id: format_graph_object_id(obj_id, graph.identifier_size()),
            dominates,
            immediate_dominator: None,
            retained_size: retained,
            shallow_size,
        });
    }

    let edge_count = graph.reference_count();

    GraphMetrics {
        node_count: dom.node_count(),
        edge_count,
        dominators,
        dominator_root_count: Some(dom.dominated_by(VIRTUAL_ROOT_ID).len()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::dominator::build_dominator_tree;
    use super::*;
    use crate::hprof::{ClassInfo, GcRoot, GcRootType, HeapObject, ObjectKind};

    fn make_test_graph(objects: &[(u64, u64, u64, &[u64])], gc_roots: &[u64]) -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        for &(id, class_id, size, refs) in objects {
            graph.objects.insert(
                id,
                HeapObject {
                    id,
                    class_id,
                    shallow_size: size,
                    references: refs.to_vec(),
                    field_data: Vec::new(),
                    kind: ObjectKind::Instance,
                },
            );
        }
        for &root_id in gc_roots {
            graph.gc_roots.push(GcRoot {
                object_id: root_id,
                root_type: GcRootType::StickyClass,
            });
        }
        graph
    }

    fn add_class(graph: &mut ObjectGraph, class_id: u64, name: &str, class_loader_id: u64) {
        add_class_with_super(graph, class_id, name, class_loader_id, 0);
    }

    fn add_class_with_super(
        graph: &mut ObjectGraph,
        class_id: u64,
        name: &str,
        class_loader_id: u64,
        super_class_id: u64,
    ) {
        graph.classes.insert(
            class_id,
            ClassInfo {
                class_obj_id: class_id,
                super_class_id,
                class_loader_id,
                instance_size: 16,
                name: Some(name.into()),
                instance_fields: Vec::new(),
                static_references: Vec::new(),
            },
        );
    }

    #[test]
    fn top_dominators_are_the_top_level_of_the_tree() {
        // Root(1) → A(2) → B(3) and root(4). Retained: 1=60, 2=50, 3=30, 4=5.
        // Only 1 and 4 are top level, however large the nested objects are.
        let obj_graph = make_test_graph(
            &[
                (1, 0x100, 10, &[2]),
                (2, 0x100, 20, &[3]),
                (3, 0x100, 30, &[]),
                (4, 0x100, 5, &[]),
            ],
            &[1, 4],
        );
        let dom = build_dominator_tree(&obj_graph);
        let metrics = build_graph_metrics_from_dominator(&dom, &obj_graph);

        assert_eq!(metrics.node_count, 4);
        // 4 objects, 2 reference edges (1→2, 2→3)
        assert_eq!(metrics.edge_count, 2);
        let listed: Vec<_> = metrics.dominators.iter().map(|d| d.retained_size).collect();
        assert_eq!(listed, [60, 5]);
    }

    #[test]
    fn build_graph_metrics_from_dominator_exposes_browser_navigation_fields() {
        let mut obj_graph = make_test_graph(
            &[(0x1000, 0x100, 10, &[0x2000]), (0x2000, 0x200, 20, &[])],
            &[0x1000],
        );
        add_class(&mut obj_graph, 0x100, "com.example.Root", 0);
        add_class(&mut obj_graph, 0x200, "com.example.Parent", 0);

        let dom = build_dominator_tree(&obj_graph);
        let metrics = build_graph_metrics_from_dominator(&dom, &obj_graph);

        assert_eq!(metrics.dominators.len(), 1);
        assert_eq!(metrics.dominators[0].name, "com.example.Root");
        assert_eq!(metrics.dominators[0].class_name, "com.example.Root");
        assert_eq!(metrics.dominators[0].object_id, "0x0000000000001000");
        assert_eq!(metrics.dominators[0].shallow_size, 10);
        assert_eq!(metrics.dominators[0].dominates, 1);
    }

    #[test]
    fn histogram_groups_by_class() {
        let mut graph = make_test_graph(
            &[(1, 100, 10, &[2]), (2, 100, 20, &[]), (3, 200, 30, &[])],
            &[1, 3],
        );
        add_class(&mut graph, 100, "com.example.Cache", 0);
        add_class(&mut graph, 200, "com.example.Listener", 0);

        let histogram = build_histogram(&graph, HistogramGroupBy::Class);

        assert_eq!(histogram.total_instances, 3);
        assert_eq!(histogram.total_shallow_size, 60);
        assert_eq!(histogram.entries.len(), 2);
        assert_eq!(histogram.entries[0].key, "com.example.Cache");
        assert_eq!(histogram.entries[0].instance_count, 2);
        assert_eq!(histogram.entries[0].shallow_size, 30);
        assert_eq!(histogram.entries[0].retained_size, 30);
        assert_eq!(histogram.entries[1].key, "com.example.Listener");
    }

    #[test]
    fn histogram_groups_by_package_prefix() {
        let mut graph = make_test_graph(
            &[(1, 100, 10, &[]), (2, 200, 20, &[]), (3, 300, 30, &[])],
            &[1, 2, 3],
        );
        add_class(&mut graph, 100, "com.example.cache.CacheA", 0);
        add_class(&mut graph, 200, "com.example.cache.CacheB", 0);
        add_class(&mut graph, 300, "DefaultClass", 0);

        let histogram = build_histogram(&graph, HistogramGroupBy::Package);

        assert_eq!(histogram.entries.len(), 2);
        let cache_group = histogram
            .entries
            .iter()
            .find(|entry| entry.key == "com.example.cache")
            .unwrap();
        let default_group = histogram
            .entries
            .iter()
            .find(|entry| entry.key == "<default>")
            .unwrap();
        assert_eq!(cache_group.instance_count, 2);
        assert_eq!(default_group.instance_count, 1);
    }

    #[test]
    fn histogram_lists_classes_without_instances() {
        let mut graph = make_test_graph(&[(100, 900, 16, &[])], &[100]);
        add_class(&mut graph, 100, "com.example.Unused", 0);
        add_class(&mut graph, 200, "com.example.Unloaded", 0);
        add_class(&mut graph, 900, "java.lang.Class", 0);

        let histogram = build_histogram(&graph, HistogramGroupBy::Class);

        // 200 has no class object in the heap, so it has no row.
        let rows: Vec<_> = histogram
            .entries
            .iter()
            .map(|e| (e.key.as_str(), e.instance_count, e.shallow_size))
            .collect();
        assert_eq!(
            rows,
            [("java.lang.Class", 1, 16), ("com.example.Unused", 0, 0)]
        );
    }

    #[test]
    fn histogram_handles_empty_graph() {
        let graph = ObjectGraph::new(8);
        let histogram = build_histogram(&graph, HistogramGroupBy::Class);

        assert_eq!(histogram.total_instances, 0);
        assert_eq!(histogram.total_shallow_size, 0);
        assert!(histogram.entries.is_empty());
    }

    /// Three-level hierarchy: Root(100, super=0) <- Mid(200, super=100) <-
    /// Leaf(300, super=200), plus a second leaf OtherLeaf(350, super=200)
    /// sharing Mid as its immediate superclass. Proves both the per-level
    /// walk (Leaf instances resolve to "Mid", Mid's own instance resolves to
    /// "Root", Root's own instance resolves to the root sentinel) and the
    /// aggregation value MAT's "group by superclass" is meant to provide:
    /// Leaf and OtherLeaf instances are distinct classes but land in the
    /// same "com.example.Mid" bucket because they share an immediate
    /// superclass.
    #[test]
    fn histogram_groups_by_immediate_superclass_across_a_three_level_hierarchy() {
        let mut graph = make_test_graph(
            &[
                (1, 300, 10, &[]), // Leaf instance
                (2, 300, 20, &[]), // Leaf instance
                (3, 200, 30, &[]), // Mid instance
                (4, 100, 40, &[]), // Root instance
                (5, 350, 5, &[]),  // OtherLeaf instance
            ],
            &[1, 2, 3, 4, 5],
        );
        add_class_with_super(&mut graph, 100, "com.example.Root", 0, 0);
        add_class_with_super(&mut graph, 200, "com.example.Mid", 0, 100);
        add_class_with_super(&mut graph, 300, "com.example.Leaf", 0, 200);
        add_class_with_super(&mut graph, 350, "com.example.OtherLeaf", 0, 200);

        let histogram = build_histogram(&graph, HistogramGroupBy::Superclass);

        assert_eq!(histogram.total_instances, 5);
        assert_eq!(histogram.total_shallow_size, 105);

        let mid_group = histogram
            .entries
            .iter()
            .find(|entry| entry.key == "com.example.Mid")
            .expect("Leaf + OtherLeaf instances group under their shared immediate superclass Mid");
        assert_eq!(mid_group.instance_count, 3); // 2 Leaf + 1 OtherLeaf
        assert_eq!(mid_group.shallow_size, 35);
        assert_eq!(mid_group.parent_key.as_deref(), Some("com.example.Root"));

        let root_group = histogram
            .entries
            .iter()
            .find(|entry| entry.key == "com.example.Root")
            .expect("Mid's own instance groups under its immediate superclass Root");
        assert_eq!(root_group.instance_count, 1);
        assert_eq!(root_group.shallow_size, 30);
        assert_eq!(root_group.parent_key.as_deref(), Some("<java.lang.Object>"));

        let object_group = histogram
            .entries
            .iter()
            .find(|entry| entry.key == "<java.lang.Object>")
            .expect("Root's own instance has no named superclass (super_class_id == 0)");
        assert_eq!(object_group.instance_count, 1);
        assert_eq!(object_group.shallow_size, 40);
        assert_eq!(object_group.parent_key, None);

        let serialized = serde_json::to_value(&histogram).expect("histogram must serialize");
        let mid_wire_entry = serialized["entries"]
            .as_array()
            .and_then(|entries| {
                entries
                    .iter()
                    .find(|entry| entry["key"] == "com.example.Mid")
            })
            .expect("serialized Mid bucket");
        assert_eq!(mid_wire_entry["parent_key"], "com.example.Root");
    }

    #[test]
    fn histogram_group_by_superclass_falls_back_to_unknown_for_unresolved_class() {
        // Object references a class_id with no corresponding ClassInfo entry.
        let graph = make_test_graph(&[(1, 999, 10, &[])], &[1]);
        let histogram = build_histogram(&graph, HistogramGroupBy::Superclass);

        assert_eq!(histogram.entries.len(), 1);
        assert_eq!(histogram.entries[0].key, "<unknown>");
    }

    #[test]
    fn histogram_superclass_parent_is_omitted_when_parent_bucket_is_not_returned() {
        let mut graph = make_test_graph(&[(1, 300, 10, &[])], &[1]);
        add_class_with_super(&mut graph, 100, "com.example.Root", 0, 0);
        add_class_with_super(&mut graph, 200, "com.example.Mid", 0, 100);
        add_class_with_super(&mut graph, 300, "com.example.Leaf", 0, 200);

        let histogram = build_histogram(&graph, HistogramGroupBy::Superclass);

        assert_eq!(histogram.entries.len(), 1);
        assert_eq!(histogram.entries[0].key, "com.example.Mid");
        assert_eq!(histogram.entries[0].parent_key, None);
    }

    /// A self-referential class (its own `super_class_id` points back at
    /// itself) -- the simplest possible cyclic/adversarial HPROF shape.
    /// Mirrors `classloader::resolve_loader_chain`'s own self-referential
    /// regression test (M13): this must terminate, not infinite-loop, and
    /// the histogram build as a whole must still complete.
    #[test]
    fn resolve_superclass_chain_self_referential_class_does_not_hang_and_returns_empty() {
        let mut graph = ObjectGraph::new(8);
        add_class_with_super(&mut graph, 100, "com.example.SelfLoopClass", 0, 100);

        let chain = resolve_superclass_chain(&graph, 100, MAX_SUPERCLASS_CHAIN_DEPTH);

        assert!(chain.is_empty());
    }

    #[test]
    fn histogram_group_by_superclass_on_self_referential_class_does_not_hang() {
        let mut graph = make_test_graph(&[(1, 100, 10, &[])], &[1]);
        add_class_with_super(&mut graph, 100, "com.example.SelfLoopClass", 0, 100);

        let histogram = build_histogram(&graph, HistogramGroupBy::Superclass);

        assert_eq!(histogram.total_instances, 1);
        assert_eq!(histogram.entries.len(), 1);
        assert_eq!(histogram.entries[0].key, "<java.lang.Object>");
    }

    /// A longer cycle: X(100) -> Y(200) -> X(100) -> ... . Must stop after
    /// visiting Y once, not loop until max_depth.
    #[test]
    fn resolve_superclass_chain_two_node_cycle_terminates_after_first_repeat() {
        let mut graph = ObjectGraph::new(8);
        add_class_with_super(&mut graph, 100, "com.example.X", 0, 200); // X: super Y
        add_class_with_super(&mut graph, 200, "com.example.Y", 0, 100); // Y: super X

        let chain = resolve_superclass_chain(&graph, 100, MAX_SUPERCLASS_CHAIN_DEPTH);

        // X -> Y, then Y's super (X) is already visited: stop.
        assert_eq!(chain, vec![200]);
        assert!(
            chain.len() < MAX_SUPERCLASS_CHAIN_DEPTH,
            "cycle guard must terminate well before the depth bound"
        );
    }

    /// A chain longer than `max_depth` must be truncated, not fully walked
    /// -- proves max_depth is an independent, respected bound and not just a
    /// fallback for the cycle guard.
    #[test]
    fn resolve_superclass_chain_respects_max_depth_on_a_longer_acyclic_chain() {
        let mut graph = ObjectGraph::new(8);
        add_class_with_super(&mut graph, 1, "com.example.Gen0", 0, 0); // root
        add_class_with_super(&mut graph, 2, "com.example.Gen1", 0, 1);
        add_class_with_super(&mut graph, 3, "com.example.Gen2", 0, 2);
        add_class_with_super(&mut graph, 4, "com.example.Gen3", 0, 3);
        add_class_with_super(&mut graph, 5, "com.example.Gen4", 0, 4);

        let full_chain = resolve_superclass_chain(&graph, 5, MAX_SUPERCLASS_CHAIN_DEPTH);
        assert_eq!(full_chain, vec![4, 3, 2, 1]);

        let truncated = resolve_superclass_chain(&graph, 5, 3);
        assert_eq!(truncated, vec![4, 3, 2]);
        assert_eq!(truncated.len(), 3);
    }

    /// 1 is a root and holds 2. 5 holds the cycle 3 <-> 4; 6 is a cycle of its own.
    fn graph_with_garbage() -> ObjectGraph {
        let mut graph = make_test_graph(
            &[
                (1, 100, 10, &[2]),
                (2, 200, 20, &[]),
                (3, 300, 30, &[4]),
                (4, 300, 40, &[3, 2]),
                (5, 300, 50, &[3]),
                (6, 300, 60, &[6]),
            ],
            &[1],
        );
        add_class(&mut graph, 100, "com.example.Root", 0);
        add_class(&mut graph, 200, "com.example.Live", 0);
        add_class(&mut graph, 300, "com.example.Dead", 0);
        graph
    }

    #[test]
    fn unreachable_objects_are_removed_and_recorded() {
        let mut graph = graph_with_garbage();

        // One of the removed objects is a class.
        add_class(&mut graph, 4, "com.example.Unloaded", 0);

        handle_unreachable(&mut graph, false);

        assert_eq!(graph.objects.len(), 2);
        assert!(!graph.classes.contains_key(&4));
        assert!(graph.classes.contains_key(&200));
        assert_eq!(graph.unreachable.total_count, 4);
        assert_eq!(graph.unreachable.total_shallow_size, 180);
        assert_eq!(graph.unreachable.by_class.len(), 1);
        assert_eq!(graph.unreachable.by_class[0].class_name, "com.example.Dead");
    }

    /// The roots added to garbage in which object `n` + 1 references `references[n]`.
    fn added_roots(references: &[&[ObjectId]]) -> Vec<ObjectId> {
        let objects: Vec<_> = (1..)
            .zip(references)
            .map(|(id, &to)| (id, 300, 10, to))
            .collect();
        let mut graph = make_test_graph(&objects, &[]);
        add_class(&mut graph, 300, "com.example.Dead", 0);
        handle_unreachable(&mut graph, true);
        assert_eq!(graph.objects.len(), references.len());
        let added = graph.gc_roots.iter();
        let mut added: Vec<ObjectId> = added.map(|root| root.object_id).collect();
        added.sort_unstable();
        added
    }

    #[test]
    fn kept_unreachable_objects_get_roots_only_where_nothing_leads() {
        let mut graph = graph_with_garbage();

        handle_unreachable(&mut graph, true);

        assert_eq!(graph.objects.len(), 6);
        let mut added: Vec<ObjectId> = graph
            .gc_roots
            .iter()
            .filter(|root| root.root_type == GcRootType::Unreachable)
            .map(|root| root.object_id)
            .collect();
        added.sort_unstable();
        assert_eq!(added, [5, 6]);
    }

    /// Each expected answer is what MAT gave for a dump of these objects.
    #[test]
    fn the_root_of_an_unreachable_cycle_is_the_one_mat_takes() {
        // A plain cycle: the lowest address, whatever the order of the references.
        assert_eq!(added_roots(&[&[2], &[3], &[1]]), [1]);
        assert_eq!(added_roots(&[&[3], &[1], &[2]]), [1]);
        // The object with two referrers and as many references goes first.
        assert_eq!(added_roots(&[&[3], &[3], &[1, 2]]), [3]);
        // It has two referrers but one reference, so it does not.
        assert_eq!(added_roots(&[&[2], &[3], &[1, 2]]), [1]);
        // A pair goes before the chain it leads to; a longer cycle after it.
        assert_eq!(added_roots(&[&[2], &[], &[4], &[3, 1]]), [3]);
        assert_eq!(added_roots(&[&[2], &[], &[4], &[5, 1], &[3]]), [1, 3]);
        // An end of a chain is never a root before the cycle that leads there.
        assert_eq!(added_roots(&[&[], &[3], &[4, 1], &[2]]), [2]);
    }

    #[test]
    fn a_surplus_of_references_counts_up_to_seven() {
        // Two hubs, each referenced by the other and by an object of its own; the
        // rest of what they reference are ends.
        let hubs = |first: u64, second: u64| {
            let ends = |from: u64, count: u64| (from..from + count).collect::<Vec<_>>();
            let one = [vec![2, 3], ends(5, first)].concat();
            let two = [vec![1, 4], ends(5 + first, second)].concat();
            let mut all: Vec<&[u64]> = vec![&one, &two, &[1], &[2]];
            all.resize(4 + (first + second) as usize, &[]);
            added_roots(&all)
        };
        assert_eq!(hubs(6, 7), [2]);
        assert_eq!(hubs(7, 8), [1]);
    }

    #[test]
    fn fully_reachable_graph_has_no_unreachable_objects() {
        let mut graph = make_test_graph(&[(1, 100, 10, &[2]), (2, 200, 20, &[])], &[1]);

        handle_unreachable(&mut graph, false);

        assert_eq!(graph.objects.len(), 2);
        assert_eq!(graph.unreachable.total_count, 0);
        assert!(graph.unreachable.by_class.is_empty());
    }
}
