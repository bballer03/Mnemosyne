use crate::graph::{metrics::resolve_class_loader_name, DominatorTree};
use crate::hprof::{FieldValue, ObjectId};
use crate::operation::until_stopped;
use crate::snapshot::Snapshot;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

const LEAK_RETAINED_THRESHOLD_BYTES: u64 = 8 * 1024 * 1024;
const LEAK_MAX_CLASS_COUNT: usize = 3;

/// Default bound for `resolve_loader_chain`'s ancestor walk. Real JVM
/// classloader hierarchies are shallow (2-4 levels: bootstrap -> platform ->
/// system -> webapp), so this cap is generous headroom rather than a tight
/// limit -- it exists purely as a termination guard against adversarial or
/// malformed HPROF data (see R2 in the M13 design doc), not because deep
/// legitimate chains are expected.
const MAX_LOADER_CHAIN_DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassLoaderInfo {
    /// 0 is the bootstrap loader, which is no object of the heap.
    pub object_id: ObjectId,
    pub class_name: String,
    pub loaded_class_count: usize,
    pub instance_count: usize,
    pub total_shallow_bytes: u64,
    pub retained_bytes: Option<u64>,
    pub parent_loader: Option<ObjectId>,
    pub unique_class_count: usize,
    /// Parent, grandparent, ... up to `MAX_LOADER_CHAIN_DEPTH`, in ascending
    /// generation order (index 0 is the immediate parent). Does not include
    /// this loader itself. Empty if this loader has no parent.
    pub ancestor_chain: Vec<ObjectId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassLoaderLeakCandidate {
    pub object_id: ObjectId,
    pub class_name: String,
    pub retained_bytes: u64,
    pub loaded_class_count: usize,
    pub reason: String,
}

/// A class name loaded by two or more distinct classloaders -- MAT's
/// "Duplicate Classes" signal, and the actual defining pattern of the
/// classic Tomcat/Jetty/Spring hot-redeploy classloader leak.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateClassGroup {
    pub class_name: String,
    /// Sorted ascending for determinism.
    pub loader_object_ids: Vec<ObjectId>,
    pub loader_count: usize,
    /// Classes of this name: more than `loader_count` if a loader has several.
    #[serde(default)]
    pub class_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ClassLoaderReport {
    pub loaders: Vec<ClassLoaderInfo>,
    pub potential_leaks: Vec<ClassLoaderLeakCandidate>,
    pub duplicate_classes: Vec<DuplicateClassGroup>,
    /// Names that a single loader defined more than once. The JVM does that for
    /// its anonymous classes, so they are no sign of a leak.
    #[serde(default)]
    pub same_loader_duplicates: Vec<DuplicateClassGroup>,
}

impl ClassLoaderReport {
    /// What the duplicate class list leaves out, or `None` if nothing.
    pub fn same_loader_note(&self) -> Option<String> {
        let names = self.same_loader_duplicates.len();
        let classes: usize = self
            .same_loader_duplicates
            .iter()
            .map(|group| group.class_count)
            .sum();
        (names > 0).then(|| {
            format!(
                "Not listed as duplicates: {names} class name(s) that one loader defined \
                 several times ({classes} classes)."
            )
        })
    }
}

#[derive(Default)]
struct LoaderAggregate {
    loaded_class_count: usize,
    instance_count: usize,
    total_shallow_bytes: u64,
}

/// Every class loader in the graph, also those that defined no class.
pub fn analyze_classloaders(
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
) -> ClassLoaderReport {
    let mut by_loader: HashMap<ObjectId, LoaderAggregate> = HashMap::new();

    for class_info in graph.classes() {
        by_loader
            .entry(class_info.class_loader_id)
            .or_default()
            .loaded_class_count += 1;
    }

    for object in until_stopped(graph.objects()) {
        let Some(class_info) = graph.class(object.class_id()) else {
            continue;
        };
        let aggregate = by_loader.entry(class_info.class_loader_id).or_default();
        aggregate.instance_count += 1;
        aggregate.total_shallow_bytes += object.shallow_size();
    }

    let loader_classes: HashSet<ObjectId> = graph
        .classes()
        .map(|class| class.class_obj_id)
        .filter(|&class_id| is_loader_class(graph, class_id))
        .collect();
    for object in until_stopped(graph.objects()) {
        if loader_classes.contains(&object.class_id()) {
            by_loader.entry(object.id()).or_default();
        }
    }

    // Single pass over graph.classes, grouped by normalized class name to
    // its distinct set of class_loader_id values. Both duplicate_classes and
    // every loader's unique_class_count are derived from this one grouping
    // rather than scanning graph.classes twice for two different purposes.
    let groups = group_classes_by_normalized_name(graph);
    let unique_class_counts = compute_unique_class_counts(&groups);
    let (duplicate_classes, same_loader_duplicates) = build_duplicate_groups(groups);

    let mut loaders: Vec<ClassLoaderInfo> = by_loader
        .into_iter()
        .map(|(loader_id, aggregate)| {
            let unique_class_count = unique_class_counts.get(&loader_id).copied().unwrap_or(0);
            build_loader_info(graph, dominator, loader_id, aggregate, unique_class_count)
        })
        .collect();

    loaders.sort_by(|left, right| {
        right
            .retained_bytes
            .unwrap_or(0)
            .cmp(&left.retained_bytes.unwrap_or(0))
            .then_with(|| right.total_shallow_bytes.cmp(&left.total_shallow_bytes))
            .then_with(|| left.object_id.cmp(&right.object_id))
    });

    let potential_leaks = loaders.iter().filter_map(build_leak_candidate).collect();

    ClassLoaderReport {
        loaders,
        potential_leaks,
        duplicate_classes,
        same_loader_duplicates,
    }
}

/// Cross-loader duplicate-class detection, standalone. Groups `graph.classes`
/// by normalized class name and keeps only groups where the set of distinct
/// `class_loader_id` values has size >= 2 -- a class loaded twice by the
/// exact same loader id is not a duplicate in this sense.
pub fn detect_duplicate_classes(graph: &impl Snapshot) -> Vec<DuplicateClassGroup> {
    build_duplicate_groups(group_classes_by_normalized_name(graph)).0
}

/// Groups `graph.classes` by normalized class name, collecting the distinct
/// `class_loader_id` values (sorted ascending) that declare a class object
/// under that name.
fn group_classes_by_normalized_name(graph: &impl Snapshot) -> Vec<DuplicateClassGroup> {
    let mut grouping: HashMap<String, (BTreeSet<ObjectId>, usize)> = HashMap::new();

    for class_info in graph.classes() {
        let Some(name) = class_info.name.as_deref() else {
            continue;
        };
        let (loaders, class_count) = grouping.entry(name.to_string()).or_default();
        loaders.insert(class_info.class_loader_id);
        *class_count += 1;
    }

    grouping
        .into_iter()
        .map(|(class_name, (loaders, class_count))| DuplicateClassGroup {
            class_name,
            loader_count: loaders.len(),
            loader_object_ids: loaders.into_iter().collect(),
            class_count,
        })
        .collect()
}

/// For every class name owned by exactly one distinct loader, credit that
/// loader with one unique class.
fn compute_unique_class_counts(groups: &[DuplicateClassGroup]) -> HashMap<ObjectId, usize> {
    let mut counts: HashMap<ObjectId, usize> = HashMap::new();

    for group in groups {
        if let [only_loader] = group.loader_object_ids.as_slice() {
            *counts.entry(*only_loader).or_insert(0) += 1;
        }
    }

    counts
}

/// The names that several loaders share, and those that one loader repeats.
fn build_duplicate_groups(
    mut groups: Vec<DuplicateClassGroup>,
) -> (Vec<DuplicateClassGroup>, Vec<DuplicateClassGroup>) {
    groups.retain(|group| group.class_count >= 2);

    groups.sort_by(|left, right| {
        right
            .loader_count
            .cmp(&left.loader_count)
            .then_with(|| left.class_name.cmp(&right.class_name))
    });

    groups
        .into_iter()
        .partition(|group| group.loader_count >= 2)
}

fn is_loader_class(graph: &impl Snapshot, class_id: ObjectId) -> bool {
    let mut current = class_id;
    // Bounded, because a broken dump can hold a superclass cycle.
    for _ in 0..graph.class_count() {
        let Some(class) = graph.class(current) else {
            return false;
        };
        if class.name.as_deref() == Some("java.lang.ClassLoader") {
            return true;
        }
        current = class.super_class_id;
    }
    false
}

fn build_loader_info(
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
    loader_id: ObjectId,
    aggregate: LoaderAggregate,
    unique_class_count: usize,
) -> ClassLoaderInfo {
    let class_name = resolve_class_loader_name(graph, loader_id);
    let parent_loader = resolve_parent_loader(graph, loader_id);
    let ancestor_chain = resolve_loader_chain(graph, loader_id, MAX_LOADER_CHAIN_DEPTH);

    ClassLoaderInfo {
        object_id: loader_id,
        class_name,
        loaded_class_count: aggregate.loaded_class_count,
        instance_count: aggregate.instance_count,
        total_shallow_bytes: aggregate.total_shallow_bytes,
        retained_bytes: dominator.map(|dom| dom.retained_size(loader_id)),
        parent_loader,
        unique_class_count,
        ancestor_chain,
    }
}

/// Resolves a single loader's `parent` field to its parent classloader's
/// object ID, if any. This is the single-edge resolution that
/// `resolve_loader_chain` repeats to walk a full ancestor chain.
fn resolve_parent_loader(graph: &impl Snapshot, loader_id: ObjectId) -> Option<ObjectId> {
    let loader_object = graph.object(loader_id)?;
    match graph.field(loader_object, "parent") {
        Some(FieldValue::ObjectRef(Some(parent_id))) => Some(parent_id),
        _ => None,
    }
}

/// Walks the `parent`-field resolution repeatedly starting from `loader_id`'s
/// own parent (not including `loader_id` itself), up to `max_depth` entries.
/// Stops early when a loader has no parent, or when a cycle is detected (a
/// previously-visited loader id would be revisited) -- the bounded depth
/// alone is not the only guard; the visited-set check terminates on a cycle
/// well before `max_depth` would ever be reached. See M13 design doc R2.
pub fn resolve_loader_chain(
    graph: &impl Snapshot,
    loader_id: ObjectId,
    max_depth: usize,
) -> Vec<ObjectId> {
    let mut chain = Vec::new();
    let mut visited: HashSet<ObjectId> = HashSet::new();
    visited.insert(loader_id);

    let mut current = loader_id;
    while chain.len() < max_depth {
        let Some(parent_id) = resolve_parent_loader(graph, current) else {
            break;
        };
        if !visited.insert(parent_id) {
            // Cycle detected: this loader id has already been visited in
            // this walk. Terminate rather than looping until max_depth.
            break;
        }
        chain.push(parent_id);
        current = parent_id;
    }

    chain
}

fn build_leak_candidate(loader: &ClassLoaderInfo) -> Option<ClassLoaderLeakCandidate> {
    let retained_bytes = loader.retained_bytes?;
    if retained_bytes < LEAK_RETAINED_THRESHOLD_BYTES {
        return None;
    }
    // The bootstrap loader lives as long as the JVM, and a loader without
    // classes says nothing about them.
    if loader.object_id == 0 || !(1..=LEAK_MAX_CLASS_COUNT).contains(&loader.loaded_class_count) {
        return None;
    }

    Some(ClassLoaderLeakCandidate {
        object_id: loader.object_id,
        class_name: loader.class_name.clone(),
        retained_bytes,
        loaded_class_count: loader.loaded_class_count,
        reason: format!(
            "Retains {:.2} MB but loads only {} classes",
            retained_bytes as f64 / (1024.0 * 1024.0),
            loader.loaded_class_count
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::build_dominator_tree;
    use crate::hprof::ObjectGraph;
    use crate::hprof::{
        field_types, ClassInfo, FieldDescriptor, GcRoot, GcRootType, HeapObject, ObjectKind,
    };

    /// Registers a loader class with a single `parent` (OBJECT-typed)
    /// instance field, so loader instances of this class can carry a
    /// `parent` reference readable via `read_field`/`resolve_parent_loader`.
    fn add_loader_class(graph: &mut ObjectGraph, class_id: u64, name: &str) {
        graph.classes.insert(
            class_id,
            ClassInfo {
                class_obj_id: class_id,
                super_class_id: 0,
                class_loader_id: 0,
                instance_size: 8,
                name: Some(name.into()),
                instance_fields: vec![FieldDescriptor {
                    name: Some("parent".into()),
                    field_type: field_types::OBJECT,
                }],
                static_references: Vec::new(),
            },
        );
    }

    /// Adds a loader instance whose `parent` field encodes `parent_id` (0
    /// meaning no parent, matching HPROF's null-reference convention).
    fn add_loader_object(graph: &mut ObjectGraph, object_id: u64, class_id: u64, parent_id: u64) {
        let mut field_data = Vec::new();
        field_data.extend_from_slice(&parent_id.to_be_bytes());

        let references = if parent_id != 0 {
            vec![parent_id]
        } else {
            Vec::new()
        };

        graph.objects.insert(
            object_id,
            HeapObject {
                id: object_id,
                class_id,
                shallow_size: 16,
                references,
                field_data,
                kind: ObjectKind::Instance,
            },
        );
    }

    fn add_class(graph: &mut ObjectGraph, class_id: u64, name: &str, class_loader_id: u64) {
        graph.classes.insert(
            class_id,
            ClassInfo {
                class_obj_id: class_id,
                super_class_id: 0,
                class_loader_id,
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

    /// GC root -> Loader(1, com.example.Loader, bootstrap) -> BigLeaked(2,
    /// com.example.BigLeaked, loaded by loader 1, ~9 MB shallow). Loader 1
    /// declares exactly one class (BigLeaked) -- above the retained-bytes
    /// threshold and at/under the loaded-class-count ceiling, so it must be
    /// flagged as a potential leak.
    fn build_leaky_loader_graph() -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 100, "com.example.Loader", 0);
        add_class(&mut graph, 200, "com.example.BigLeaked", 1);

        add_object(&mut graph, 1, 100, 16, &[2]);
        add_object(&mut graph, 2, 200, 9_000_000, &[]);
        add_root(&mut graph, 1);

        graph
    }

    #[test]
    fn loader_with_few_classes_and_high_retained_size_is_flagged() {
        let graph = build_leaky_loader_graph();
        let dominator = build_dominator_tree(&graph);

        let report = analyze_classloaders(&graph, Some(&dominator));

        assert_eq!(report.potential_leaks.len(), 1);
        let leak = &report.potential_leaks[0];
        assert_eq!(leak.object_id, 1);
        assert_eq!(leak.class_name, "com.example.Loader");
        assert_eq!(leak.loaded_class_count, 1);
        assert!(leak.retained_bytes >= LEAK_RETAINED_THRESHOLD_BYTES);
        assert!(leak.reason.contains("Retains"));
    }

    #[test]
    fn loader_below_retained_threshold_is_not_flagged() {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 100, "com.example.SmallLoader", 0);
        add_class(&mut graph, 200, "com.example.Small", 1);
        add_object(&mut graph, 1, 100, 16, &[2]);
        add_object(&mut graph, 2, 200, 1_024, &[]);
        add_root(&mut graph, 1);

        let dominator = build_dominator_tree(&graph);
        let report = analyze_classloaders(&graph, Some(&dominator));

        assert!(report.potential_leaks.is_empty());
    }

    #[test]
    fn loader_with_many_classes_above_ceiling_is_not_flagged_even_if_large() {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 100, "com.example.BusyLoader", 0);
        let mut references = Vec::new();
        for i in 0..5u64 {
            let class_id = 200 + i;
            add_class(&mut graph, class_id, &format!("com.example.Class{i}"), 1);
            let object_id = 10 + i;
            add_object(&mut graph, object_id, class_id, 2_000_000, &[]);
            references.push(object_id);
        }
        add_object(&mut graph, 1, 100, 16, &references);
        add_root(&mut graph, 1);

        let dominator = build_dominator_tree(&graph);
        let report = analyze_classloaders(&graph, Some(&dominator));

        assert!(report.potential_leaks.is_empty());
    }

    #[test]
    fn no_dominator_tree_yields_no_leak_candidates() {
        let graph = build_leaky_loader_graph();

        let report = analyze_classloaders(&graph, None);

        assert!(report.potential_leaks.is_empty());
    }

    /// Two distinct loader objects (1 and 2), each with their own class
    /// object for "com.example.webapp.RequestHandler" -- the classic
    /// "redeployed webapp" shape: same class name, two different
    /// classloaders, neither aware of the other's existence.
    fn build_redeployed_webapp_graph() -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        // Loader classes (declared by the bootstrap loader, id 0).
        add_class(&mut graph, 100, "com.example.webapp.WebappLoader", 0);
        add_class(&mut graph, 101, "com.example.webapp.WebappLoader", 0);

        // First generation: loader 1 loads RequestHandler (class obj 200).
        add_class(&mut graph, 200, "com.example.webapp.RequestHandler", 1);
        // Second generation: loader 2 loads its own RequestHandler (class obj 201).
        add_class(&mut graph, 201, "com.example.webapp.RequestHandler", 2);

        add_object(&mut graph, 1, 100, 16, &[10]);
        add_object(&mut graph, 2, 101, 16, &[11]);
        add_object(&mut graph, 10, 200, 64, &[]);
        add_object(&mut graph, 11, 201, 64, &[]);
        add_root(&mut graph, 1);
        add_root(&mut graph, 2);

        graph
    }

    #[test]
    fn a_loader_without_classes_is_listed_and_never_a_leak() {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 100, "java.lang.ClassLoader", 0);
        add_class(&mut graph, 101, "com.example.IdleLoader", 0);
        graph.classes.get_mut(&101).unwrap().super_class_id = 100;
        add_object(&mut graph, 1, 101, 9_000_000, &[]);
        add_root(&mut graph, 1);

        let report = analyze_classloaders(&graph, Some(&build_dominator_tree(&graph)));

        let counts: Vec<_> = report
            .loaders
            .iter()
            .map(|loader| (loader.object_id, loader.loaded_class_count))
            .collect();
        assert_eq!(counts, [(1, 0), (0, 2)]);
        assert!(report.potential_leaks.is_empty());
    }

    #[test]
    fn class_loaded_by_two_distinct_loaders_is_one_duplicate_group() {
        let graph = build_redeployed_webapp_graph();

        let duplicates = detect_duplicate_classes(&graph);

        assert_eq!(duplicates.len(), 1);
        let group = &duplicates[0];
        assert_eq!(group.class_name, "com.example.webapp.RequestHandler");
        assert_eq!(group.loader_count, 2);
        assert_eq!(group.loader_object_ids, vec![1, 2]);
    }

    #[test]
    fn class_loaded_twice_by_same_loader_is_not_a_duplicate_group() {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 100, "com.example.SoloLoader", 0);
        // Two class objects, same normalized name, but declared by the SAME
        // loader (id 1) -- must not be treated as a cross-loader duplicate.
        add_class(&mut graph, 200, "com.example.Widget", 1);
        add_class(&mut graph, 201, "com.example.Widget", 1);

        add_object(&mut graph, 1, 100, 16, &[10, 11]);
        add_object(&mut graph, 10, 200, 32, &[]);
        add_object(&mut graph, 11, 201, 32, &[]);
        add_root(&mut graph, 1);

        let duplicates = detect_duplicate_classes(&graph);

        assert!(duplicates.is_empty());
        let repeated = analyze_classloaders(&graph, None).same_loader_duplicates;
        assert_eq!(repeated.len(), 1);
        assert_eq!(repeated[0].class_name, "com.example.Widget");
        assert_eq!((repeated[0].loader_count, repeated[0].class_count), (1, 2));
    }

    #[test]
    fn build_leaky_loader_graph_fixture_has_no_duplicate_classes() {
        let graph = build_leaky_loader_graph();
        let dominator = build_dominator_tree(&graph);

        let report = analyze_classloaders(&graph, Some(&dominator));

        assert_eq!(report.potential_leaks.len(), 1);
        assert!(report.duplicate_classes.is_empty());
    }

    #[test]
    fn class_loaded_by_exactly_one_loader_never_appears_in_duplicate_classes() {
        let graph = build_redeployed_webapp_graph();

        let duplicates = detect_duplicate_classes(&graph);

        // WebappLoader itself (loaded once by the bootstrap loader, id 0)
        // must not appear anywhere in the duplicate groups.
        assert!(!duplicates
            .iter()
            .any(|group| group.class_name == "com.example.webapp.WebappLoader"));
    }

    /// Three loaders: loader 1 and loader 2 both load `Shared`, while loader
    /// 1 also loads `OnlyInOne` and loader 2 also loads `OnlyInTwo`. Loader 3
    /// loads only `OnlyInThree`, shared with nobody.
    fn build_three_loader_mixed_graph() -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 100, "com.example.LoaderOne", 0);
        add_class(&mut graph, 101, "com.example.LoaderTwo", 0);
        add_class(&mut graph, 102, "com.example.LoaderThree", 0);

        add_class(&mut graph, 200, "com.example.Shared", 1);
        add_class(&mut graph, 201, "com.example.OnlyInOne", 1);
        add_class(&mut graph, 202, "com.example.Shared", 2);
        add_class(&mut graph, 203, "com.example.OnlyInTwo", 2);
        add_class(&mut graph, 204, "com.example.OnlyInThree", 3);

        add_object(&mut graph, 1, 100, 16, &[20, 21]);
        add_object(&mut graph, 2, 101, 16, &[22, 23]);
        add_object(&mut graph, 3, 102, 16, &[24]);
        add_object(&mut graph, 20, 200, 32, &[]);
        add_object(&mut graph, 21, 201, 32, &[]);
        add_object(&mut graph, 22, 202, 32, &[]);
        add_object(&mut graph, 23, 203, 32, &[]);
        add_object(&mut graph, 24, 204, 32, &[]);
        add_root(&mut graph, 1);
        add_root(&mut graph, 2);
        add_root(&mut graph, 3);

        graph
    }

    #[test]
    fn unique_class_count_excludes_shared_classes_on_three_loader_fixture() {
        let graph = build_three_loader_mixed_graph();

        let report = analyze_classloaders(&graph, None);

        let loader_one = report
            .loaders
            .iter()
            .find(|loader| loader.object_id == 1)
            .expect("loader 1 present");
        let loader_two = report
            .loaders
            .iter()
            .find(|loader| loader.object_id == 2)
            .expect("loader 2 present");
        let loader_three = report
            .loaders
            .iter()
            .find(|loader| loader.object_id == 3)
            .expect("loader 3 present");

        assert_eq!(loader_one.loaded_class_count, 2);
        assert_eq!(loader_one.unique_class_count, 1); // OnlyInOne, not Shared

        assert_eq!(loader_two.loaded_class_count, 2);
        assert_eq!(loader_two.unique_class_count, 1); // OnlyInTwo, not Shared

        assert_eq!(loader_three.loaded_class_count, 1);
        assert_eq!(loader_three.unique_class_count, 1); // OnlyInThree

        let duplicates = report.duplicate_classes;
        assert_eq!(duplicates.len(), 1);
        assert_eq!(duplicates[0].class_name, "com.example.Shared");
        assert_eq!(duplicates[0].loader_count, 2);
        assert_eq!(duplicates[0].loader_object_ids, vec![1, 2]);
    }

    /// Child (3) -> parent B (2) -> grandparent A (1) -> no parent (bootstrap).
    /// Each loader also declares one class of its own (class_loader_id set
    /// to the loader's object id) so it surfaces in `report.loaders` --
    /// `analyze_classloaders`'s per-loader aggregate is keyed off
    /// `graph.classes` grouped by `class_loader_id`, same convention as
    /// every other fixture in this module.
    fn build_three_level_loader_chain_graph() -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        add_loader_class(&mut graph, 100, "com.example.LoaderClass");

        add_loader_object(&mut graph, 1, 100, 0); // A: no parent
        add_loader_object(&mut graph, 2, 100, 1); // B: parent A
        add_loader_object(&mut graph, 3, 100, 2); // C: parent B
        add_root(&mut graph, 1);
        add_root(&mut graph, 2);
        add_root(&mut graph, 3);

        add_class(&mut graph, 300, "com.example.LoadedByA", 1);
        add_class(&mut graph, 301, "com.example.LoadedByB", 2);
        add_class(&mut graph, 302, "com.example.LoadedByC", 3);

        graph
    }

    #[test]
    fn three_level_parent_chain_resolves_in_ascending_generation_order() {
        let graph = build_three_level_loader_chain_graph();

        let chain = resolve_loader_chain(&graph, 3, MAX_LOADER_CHAIN_DEPTH);

        assert_eq!(chain, vec![2, 1]);
    }

    #[test]
    fn loader_with_no_parent_has_empty_ancestor_chain() {
        let graph = build_three_level_loader_chain_graph();

        let chain = resolve_loader_chain(&graph, 1, MAX_LOADER_CHAIN_DEPTH);

        assert!(chain.is_empty());
    }

    #[test]
    fn ancestor_chain_is_populated_on_the_report_for_a_three_level_chain() {
        let graph = build_three_level_loader_chain_graph();

        let report = analyze_classloaders(&graph, None);

        let loader_c = report
            .loaders
            .iter()
            .find(|loader| loader.object_id == 3)
            .expect("loader C present");
        assert_eq!(loader_c.ancestor_chain, vec![2, 1]);

        let loader_a = report
            .loaders
            .iter()
            .find(|loader| loader.object_id == 1)
            .expect("loader A present");
        assert!(loader_a.ancestor_chain.is_empty());
    }

    /// A self-referential loader (its own `parent` field points back at
    /// itself) -- the simplest possible cyclic/adversarial HPROF shape.
    /// R2 in the M13 design doc: this must terminate, not infinite-loop.
    #[test]
    fn self_referential_parent_chain_does_not_hang_and_returns_empty() {
        let mut graph = ObjectGraph::new(8);
        add_loader_class(&mut graph, 100, "com.example.SelfLoopLoader");
        add_loader_object(&mut graph, 1, 100, 1); // parent(1) == 1
        add_root(&mut graph, 1);

        let chain = resolve_loader_chain(&graph, 1, MAX_LOADER_CHAIN_DEPTH);

        // The starting loader is pre-marked visited, so its own id as a
        // "parent" is immediately recognized as a cycle and the walk stops
        // before ever pushing anything onto the chain.
        assert!(chain.is_empty());
    }

    /// A longer cycle: X(1) -> Y(2) -> X(1) -> ... . Must stop after
    /// visiting Y once, not loop until max_depth.
    #[test]
    fn two_node_cycle_terminates_after_first_repeat_not_at_max_depth() {
        let mut graph = ObjectGraph::new(8);
        add_loader_class(&mut graph, 100, "com.example.CyclicLoader");
        add_loader_object(&mut graph, 1, 100, 2); // X: parent Y
        add_loader_object(&mut graph, 2, 100, 1); // Y: parent X
        add_root(&mut graph, 1);
        add_root(&mut graph, 2);

        let chain = resolve_loader_chain(&graph, 1, MAX_LOADER_CHAIN_DEPTH);

        // X -> Y, then Y's parent (X) is already visited: stop.
        assert_eq!(chain, vec![2]);
        assert!(
            chain.len() < MAX_LOADER_CHAIN_DEPTH,
            "cycle guard must terminate well before the depth bound"
        );
    }

    /// A 5-level straight (acyclic) chain walked with a max_depth of 3 must
    /// be truncated, not fully walked -- proves max_depth is an independent,
    /// respected bound and not just a fallback for the cycle guard.
    #[test]
    fn max_depth_truncates_a_longer_acyclic_chain() {
        let mut graph = ObjectGraph::new(8);
        add_loader_class(&mut graph, 100, "com.example.DeepLoader");
        add_loader_object(&mut graph, 1, 100, 0); // gen 0: no parent
        add_loader_object(&mut graph, 2, 100, 1); // gen 1: parent 1
        add_loader_object(&mut graph, 3, 100, 2); // gen 2: parent 2
        add_loader_object(&mut graph, 4, 100, 3); // gen 3: parent 3
        add_loader_object(&mut graph, 5, 100, 4); // gen 4: parent 4
        for id in 1..=5 {
            add_root(&mut graph, id);
        }

        let full_chain = resolve_loader_chain(&graph, 5, MAX_LOADER_CHAIN_DEPTH);
        assert_eq!(full_chain, vec![4, 3, 2, 1]);

        let truncated = resolve_loader_chain(&graph, 5, 3);
        assert_eq!(truncated, vec![4, 3, 2]);
        assert_eq!(truncated.len(), 3);
    }
}
