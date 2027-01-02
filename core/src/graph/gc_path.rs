use crate::analysis::LIST_CEILING;
use crate::operation::{stop_asked, until_stopped, OperationPhase, Progress};
use crate::snapshot::Snapshot;
use crate::{
    analysis::ProvenanceMarker,
    errors::{CoreError, CoreResult},
    hprof::{parse_hprof_file_with_options, FieldValue, ParseOptions},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcPathRequest {
    pub heap_path: String,
    pub object_id: String,
    pub max_depth: Option<u32>,
    /// Parse with the unreachable objects kept; unused with a loaded graph.
    pub keep_unreachable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcPathNode {
    pub object_id: String,
    pub class_name: String,
    pub field: Option<String>,
    pub is_root: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcPathResult {
    pub object_id: String,
    pub path: Vec<GcPathNode>,
    pub path_length: usize,
    /// Provenance markers (e.g. synthetic / fallback when no real path was resolved).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provenance: Vec<ProvenanceMarker>,
    /// All enumerated paths (M8 Slice 8.A), populated only by
    /// [`find_all_gc_paths`] when `--all-paths` / `--by-class` is requested.
    /// ADDITIVE field: `path` above remains the shortest/first path and is
    /// untouched by this addition, so today's `gc-path` (no new flags)
    /// output — text and JSON — stays byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_paths: Option<Vec<Vec<GcPathNode>>>,
    /// True when the shared `max_paths` budget capped enumeration before it
    /// could be considered exhaustive. Always `false` (and omitted from
    /// JSON) for the legacy single-path flow.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Shortest chain of references from a GC root to an object. When the dump
/// cannot answer, this is an error: no path is ever guessed.
pub fn find_gc_path(request: &GcPathRequest) -> CoreResult<GcPathResult> {
    // Field data is what names the field behind each reference.
    let graph = parse_hprof_file_with_options(
        &request.heap_path,
        ParseOptions {
            keep_unreachable: request.keep_unreachable,
            ..Default::default()
        },
    )?;
    find_gc_path_in_graph(
        &graph,
        &request.heap_path,
        &request.object_id,
        request.max_depth,
    )
}

/// [`find_gc_path`] on an already loaded graph, such as a snapshot.
/// `heap_path` only appears in error messages.
pub fn find_gc_path_in_graph(
    graph: &impl Snapshot,
    heap_path: &str,
    object_id: &str,
    max_depth: Option<u32>,
) -> CoreResult<GcPathResult> {
    let depth_limit = depth_limit(max_depth);
    let target_id = parse_object_id(object_id).filter(|id| graph.object(*id).is_some());
    let Some(target_id) = target_id else {
        return Err(CoreError::Unsupported(format!(
            "gc_path_object_id_not_found: object id '{object_id}' was not found in heap dump '{heap_path}'"
        )));
    };

    trace_on_object_graph(graph, target_id, depth_limit).ok_or_else(|| {
        let within = max_depth.map_or_else(String::new, |d| format!(" within {d} references"));
        CoreError::Unsupported(format!(
            "gc_path_object_id_not_found: object id '{object_id}' has no path to a GC root{within} in heap dump '{heap_path}'"
        ))
    })
}

/// No limit unless the caller asks for one: a cut search looks like "no path".
pub fn depth_limit(max_depth: Option<u32>) -> usize {
    max_depth.map_or(usize::MAX, |depth| depth as usize)
}

/// The name of the reference from `parent` to `child`, when the graph knows it.
fn edge_label(graph: &impl Snapshot, parent: u64, child: u64) -> Option<String> {
    let object = graph.object(parent)?;
    if let Some(class) = graph.class(parent) {
        // Names of static fields are not kept.
        return if class.super_class_id == child {
            Some("<super>".into())
        } else if class.class_loader_id == child {
            Some("<loader>".into())
        } else {
            None
        };
    }
    let field = graph
        .fields(object)
        .into_iter()
        .find(|(_, value)| matches!(value, FieldValue::ObjectRef(Some(id)) if *id == child))
        .map(|(name, _)| name);
    field.or_else(|| (object.class_id() == child).then(|| "<class>".into()))
}

/// The roots in the order a search starts from them: a set's own order differs
/// from run to run, and with it the path found.
fn sorted_roots(root_ids: &HashSet<u64>) -> VecDeque<u64> {
    let mut roots: Vec<u64> = root_ids.iter().copied().collect();
    roots.sort_unstable();
    roots.into()
}

/// BFS on the full ObjectGraph from GC roots to the target object.
fn trace_on_object_graph(
    graph: &impl Snapshot,
    target_id: u64,
    max_depth: usize,
) -> Option<GcPathResult> {
    let id_size = graph.identifier_size() as usize;
    let root_ids: HashSet<u64> = graph.root_object_ids().collect();

    if root_ids.is_empty() {
        return None;
    }
    graph.object(target_id)?;

    // If target is itself a root, return a single-node path
    if root_ids.contains(&target_id) {
        let class_name = graph
            .object(target_id)
            .and_then(|obj| graph.class_name(obj.class_id()))
            .map(str::to_string)
            .unwrap_or_else(|| "<unknown>".into());
        return Some(GcPathResult {
            object_id: format_object_id(target_id, id_size),
            path_length: 1,
            path: vec![GcPathNode {
                object_id: format_object_id(target_id, id_size),
                class_name,
                field: Some("ROOT".into()),
                is_root: true,
            }],
            provenance: Vec::new(),
            all_paths: None,
            truncated: false,
        });
    }

    let (parents, _) = parents_of_shortest_paths(graph, &root_ids, &[target_id], max_depth, ANY);
    // The first parent of each object is the one the search found it from.
    let mut chain = vec![target_id];
    let mut current = target_id;
    while let Some(&(parent, _)) = parents.get(&current) {
        chain.push(parent);
        current = parent;
    }
    if !root_ids.contains(&current) {
        return None;
    }
    chain.reverse();

    let nodes: Vec<GcPathNode> = chain
        .iter()
        .enumerate()
        .map(|(idx, obj_id)| {
            let is_root = idx == 0 && root_ids.contains(obj_id);
            let class_name = graph
                .object(*obj_id)
                .and_then(|obj| graph.class_name(obj.class_id()))
                .map(str::to_string)
                .unwrap_or_else(|| "<unknown>".into());
            let field = match idx.checked_sub(1) {
                Some(before) => edge_label(graph, chain[before], *obj_id),
                None => is_root.then(|| "ROOT".into()),
            };
            GcPathNode {
                object_id: format_object_id(*obj_id, id_size),
                class_name,
                field,
                is_root,
            }
        })
        .collect();

    Some(GcPathResult {
        object_id: format_object_id(target_id, id_size),
        path_length: nodes.len(),
        path: nodes,
        provenance: Vec::new(), // Real data — no provenance markers
        all_paths: None,
        truncated: false,
    })
}

/// Request to enumerate GC root paths for either a specific object or every
/// live instance of a class (M8 Slice 8.A). Exactly one of `object_id` /
/// `by_class` must be set; enumeration is bounded by a *shared* `max_paths`
/// budget across the whole request, not per-path or per-instance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AllPathsRequest {
    pub heap_path: String,
    pub object_id: Option<String>,
    pub by_class: Option<String>,
    pub max_paths: usize,
    pub max_depth: Option<u32>,
    /// Parse with the unreachable objects kept; unused with a loaded graph.
    pub keep_unreachable: bool,
}

impl AllPathsRequest {
    /// Default shared path-enumeration budget when the caller does not
    /// specify one (mirrors the CLI's `--max-paths` default).
    pub const DEFAULT_MAX_PATHS: usize = 20;
}

/// Maximum number of alternate incoming edges recorded per node during the
/// multi-parent BFS in [`enumerate_gc_paths`]. Bounds memory/work on dense
/// graphs without materially affecting typical diamond-shaped fan-in.
const ALT_PARENT_CAP: usize = 8;

/// Safety cap on backtracking steps while reconstructing paths from the
/// multi-parent BFS DAG, so a pathological graph cannot spin forever even
/// though `max_paths` already bounds the *result* count.
const MAX_BACKTRACK_WORK: usize = 50_000;

/// The most objects all the returned paths hold together: a count of paths does
/// not bound the answer, since each can be as long as the search allows.
const MAX_PATH_NODES: usize = 1_000_000;

/// A root→target chain of object ids,
/// reconstructed by [`build_paths_from_parents`] before being rendered into
/// [`GcPathNode`]s by [`chain_to_nodes`].
type PathChain = Vec<u64>;

/// Built by [`parents_of_shortest_paths`]: for each object, its parents (see
/// [`ALT_PARENT_CAP`]): the first one, then any others.
type ParentEdges = HashMap<u64, (u64, Vec<u64>)>;

/// Find every GC root path (bounded by `request.max_paths`) for a specific
/// object id, or for every live instance of a class (M8 Slice 8.A).
///
/// Reuses the same full-`ObjectGraph` parse and search as
/// [`find_gc_path`] — see [`parents_of_shortest_paths`]. Unlike [`find_gc_path`], this
/// entry point does not fall back to the budget-limited `GcGraph` or a
/// synthetic path: all-paths/by-class enumeration only makes sense against
/// real graph data, so a heap that fails to parse returns a real error
/// instead of a best-effort placeholder.
pub fn find_all_gc_paths(request: &AllPathsRequest) -> CoreResult<GcPathResult> {
    // Validate before parsing (fail fast without touching the filesystem) --
    // `find_all_gc_paths_in_graph` repeats this same check so it stays safe
    // as a standalone entry point too, but doing it here first preserves
    // this function's original fail-fast-before-I/O behavior exactly.
    validate_all_paths_request(request)?;

    let graph = parse_hprof_file_with_options(
        &request.heap_path,
        ParseOptions {
            keep_unreachable: request.keep_unreachable,
            ..Default::default()
        },
    )?;
    find_all_gc_paths_in_graph(&graph, request)
}

fn validate_all_paths_request(request: &AllPathsRequest) -> CoreResult<()> {
    match (&request.object_id, &request.by_class) {
        (Some(_), Some(_)) => Err(CoreError::InvalidInput(
            "gc-path: --object-id and --by-class are mutually exclusive".into(),
        )),
        (None, None) => Err(CoreError::InvalidInput(
            "gc-path: one of --object-id or --by-class is required".into(),
        )),
        _ => Ok(()),
    }
}

/// Graph-based all-paths/by-class enumeration (M9 Slice 9.D): the exact
/// post-parse logic [`find_all_gc_paths`] runs, extracted so a caller that
/// already has an `ObjectGraph` in hand (e.g. loaded from a snapshot cache
/// instead of parsed from `request.heap_path`) can reuse it without paying
/// for a second parse. [`find_all_gc_paths`] itself now delegates to this
/// function after its own parse -- behavior is unchanged, this is a pure
/// extraction.
///
/// `request.heap_path` is still read for the mutual-exclusion validation
/// and descriptive error/class-lookup messages below; it need not be the
/// path `graph` was originally parsed from.
pub fn find_all_gc_paths_in_graph(
    graph: &impl Snapshot,
    request: &AllPathsRequest,
) -> CoreResult<GcPathResult> {
    validate_all_paths_request(request)?;

    let depth_limit = depth_limit(request.max_depth);
    let id_size = graph.identifier_size() as usize;

    if let Some(object_id) = &request.object_id {
        let target_id = parse_object_id(object_id).filter(|id| graph.object(*id).is_some());
        let Some(target_id) = target_id else {
            return Err(CoreError::Unsupported(format!(
                "gc_path_object_id_not_found: object id '{object_id}' was not found in heap dump '{}'",
                request.heap_path
            )));
        };

        let (paths, truncated) =
            enumerate_gc_paths(graph, target_id, depth_limit, request.max_paths);
        let first_path = paths.first().cloned().unwrap_or_default();

        return Ok(GcPathResult {
            object_id: format_object_id(target_id, id_size),
            path_length: first_path.len(),
            path: first_path,
            provenance: Vec::new(),
            all_paths: Some(paths),
            truncated,
        });
    }

    let class_name = request
        .by_class
        .as_ref()
        .expect("validated above: by_class is Some when object_id is None");
    let instances = resolve_live_instances_by_class(graph, class_name);
    if instances.is_empty() {
        return Err(CoreError::Unsupported(format!(
            "gc_path_class_has_no_live_instances: no live instances of class '{class_name}' found in heap dump '{}'",
            request.heap_path
        )));
    }

    // Each instance that a root leads to gives at least one path, so no more
    // than `max_paths` of them are needed. Backtracking gives up on a path of
    // more than MAX_BACKTRACK_WORK objects.
    let root_ids: HashSet<u64> = graph.root_object_ids().collect();
    let max_paths = request.max_paths.min(LIST_CEILING);
    let take = Take {
        count: max_paths,
        depth: MAX_BACKTRACK_WORK - 1,
    };
    let (parents, too_deep) =
        parents_of_shortest_paths(graph, &root_ids, &instances, depth_limit, take);

    let mut all_paths: Vec<Vec<GcPathNode>> = Vec::new();
    let mut truncated = too_deep;
    let mut budget = max_paths;
    let mut nodes = MAX_PATH_NODES;

    for (idx, &instance_id) in instances.iter().enumerate() {
        if budget == 0 || nodes == 0 {
            truncated = true;
            break;
        }
        // Without a parent the instance is a root, or no path is short enough.
        if !parents.contains_key(&instance_id) && !root_ids.contains(&instance_id) {
            continue;
        }
        let (mut paths, hit_cap) = build_paths_from_parents(
            graph,
            id_size,
            &root_ids,
            &parents,
            instance_id,
            budget,
            &mut nodes,
        );
        if hit_cap {
            truncated = true;
        }
        budget = budget.saturating_sub(paths.len());
        all_paths.append(&mut paths);
        if budget == 0 && idx + 1 < instances.len() {
            truncated = true;
        }
    }

    let first_path = all_paths.first().cloned().unwrap_or_default();

    Ok(GcPathResult {
        object_id: format!("class:{class_name}"),
        path_length: first_path.len(),
        path: first_path,
        provenance: Vec::new(),
        all_paths: Some(all_paths),
        truncated,
    })
}

/// Resolve every live instance of `class_name` (matched against the
/// prettified class name, e.g. `com.example.Foo`) in the graph, sorted by
/// ascending object id for deterministic ordering.
pub fn resolve_live_instances_by_class(graph: &impl Snapshot, class_name: &str) -> Vec<u64> {
    let mut wanted: HashMap<u64, bool> = HashMap::new();
    // Numbers are in address order.
    let ids = graph.object_ids();
    until_stopped(0..ids.0.len())
        .filter(|&number| {
            let class_id = graph.class_of(number as u32);
            *wanted
                .entry(class_id)
                .or_insert_with(|| graph.class_name(class_id) == Some(class_name))
        })
        .map(|number| ids.0[number])
        .collect()
}

const UNREACHED: u32 = u32::MAX;

/// Which of the targets a search reads paths for.
struct Take {
    /// The first this many that are reached.
    count: usize,
    /// None that is more than this many references from its root.
    depth: usize,
}

const ANY: Take = Take {
    count: usize::MAX,
    depth: usize::MAX,
};

/// For the `targets` that `take` picks among those within `max_depth`
/// references of a root, and for every object on a shortest path to one of
/// them: the objects before it on such a path, in the order a breadth-first
/// search from the roots finds them. One search serves all targets, over
/// object numbers. The flag tells that a target was deeper than `take.depth`.
fn parents_of_shortest_paths(
    graph: &impl Snapshot,
    root_ids: &HashSet<u64>,
    targets: &[u64],
    max_depth: usize,
    take: Take,
) -> (ParentEdges, bool) {
    let ids = graph.object_ids();
    let mut depth = vec![UNREACHED; ids.0.len()];
    let mut queue: Vec<u32> = sorted_roots(root_ids)
        .into_iter()
        .filter_map(|root| graph.number_of(root))
        .collect();
    for &root in &queue {
        depth[root as usize] = 0;
    }
    let targets: Vec<u32> = targets
        .iter()
        .filter_map(|&target| graph.number_of(target))
        .collect();
    // With one target, nothing after it has to be searched.
    let only = (targets.len() == 1).then(|| targets[0]);

    let mut progress = Progress::new(OperationPhase::Analyzing, "objects", graph.object_count());
    let mut next = 0;
    while next < queue.len() && !stop_asked() {
        let node = queue[next];
        next += 1;
        progress.step();
        if only == Some(node) {
            break;
        }
        let below = depth[node as usize] + 1;
        if below as usize > max_depth {
            continue;
        }
        for reference in graph.outgoing_numbers(node) {
            if depth[reference as usize] == UNREACHED {
                depth[reference as usize] = below;
                queue.push(reference);
            }
        }
    }
    progress.finish();

    // Back from the targets, one depth at a time.
    let mut wanted = vec![false; depth.len()];
    let mut deepest = 0;
    let mut too_deep = false;
    let mut taken = 0;
    for &target in &targets {
        let at = depth[target as usize];
        if at == UNREACHED || taken == take.count {
            continue;
        }
        if at as usize > take.depth {
            too_deep = true;
            continue;
        }
        taken += 1;
        wanted[target as usize] = true;
        deepest = deepest.max(at);
    }
    let mut parents: HashMap<u32, Vec<u32>> = HashMap::new();
    for above in (0..deepest).rev() {
        // The queue is in order of depth.
        let start = queue.partition_point(|&node| depth[node as usize] < above);
        let level = queue[start..]
            .iter()
            .take_while(|&&node| depth[node as usize] == above);
        for &node in level.take_while(|_| !stop_asked()) {
            for reference in graph.outgoing_numbers(node) {
                if !wanted[reference as usize] || depth[reference as usize] != above + 1 {
                    continue;
                }
                let before = parents.entry(reference).or_default();
                if before.len() < ALT_PARENT_CAP && before.last() != Some(&node) {
                    before.push(node);
                    wanted[node as usize] = true;
                }
            }
        }
    }

    let id = |number: u32| ids.0[number as usize];
    let parents = parents
        .into_iter()
        .map(|(child, before)| {
            let others = before[1..].iter().map(|&number| id(number)).collect();
            (id(child), (id(before[0]), others))
        })
        .collect();
    (parents, too_deep)
}

/// Enumerate up to `max_paths` GC root paths to `target_id`, of the shortest
/// length, bounded by `max_depth`. Returns the discovered paths plus
/// whether enumeration was capped before it could be considered complete.
///
/// Paths are reconstructed by bounded backtracking from the target towards
/// the roots, stopping as soon as `max_paths` results are found (see
/// [`build_paths_from_parents`]).
pub fn enumerate_gc_paths(
    graph: &impl Snapshot,
    target_id: u64,
    max_depth: usize,
    max_paths: usize,
) -> (Vec<Vec<GcPathNode>>, bool) {
    if max_paths == 0 || graph.object(target_id).is_none() {
        return (Vec::new(), false);
    }

    let root_ids: HashSet<u64> = graph.root_object_ids().collect();
    let (parents, _) = parents_of_shortest_paths(graph, &root_ids, &[target_id], max_depth, ANY);
    let id_size = graph.identifier_size() as usize;
    build_paths_from_parents(
        graph,
        id_size,
        &root_ids,
        &parents,
        target_id,
        max_paths.min(LIST_CEILING),
        &mut { MAX_PATH_NODES },
    )
}

/// Bounded backtracking reconstruction of root→target paths from the
/// multi-parent BFS DAG built by [`enumerate_gc_paths`]. Stops as soon as
/// `max_paths` complete paths are found, or a safety work budget is
/// exhausted — either case honestly sets `truncated`.
fn build_paths_from_parents(
    graph: &impl Snapshot,
    id_size: usize,
    root_ids: &HashSet<u64>,
    parents: &ParentEdges,
    target_id: u64,
    max_paths: usize,
    nodes: &mut usize,
) -> (Vec<Vec<GcPathNode>>, bool) {
    let mut results: Vec<PathChain> = Vec::new();
    let mut truncated = false;
    let mut work = 0usize;
    let mut stack: Vec<(u64, PathChain)> = vec![(target_id, vec![target_id])];

    while let Some((current, chain)) = stack.pop() {
        if results.len() >= max_paths {
            truncated = true;
            break;
        }
        work += 1;
        if work > MAX_BACKTRACK_WORK {
            truncated = true;
            break;
        }

        if root_ids.contains(&current) {
            let mut complete = chain;
            complete.reverse();
            // The first path that does not fit ends the list.
            let Some(left) = nodes.checked_sub(complete.len()) else {
                *nodes = 0;
                truncated = true;
                break;
            };
            *nodes = left;
            results.push(complete);
            continue;
        }

        if let Some((first, others)) = parents.get(&current) {
            for parent_id in std::iter::once(first).chain(others) {
                let mut new_chain = chain.clone();
                new_chain.push(*parent_id);
                stack.push((*parent_id, new_chain));
            }
        }
        // Neither a root nor a parent: the search did not reach the target.
    }

    let paths = results
        .into_iter()
        .map(|chain| chain_to_nodes(graph, id_size, root_ids, chain))
        .collect();

    (paths, truncated)
}

/// Convert a root→target chain of `(object_id, field_into_this_node)` pairs
/// into rendered [`GcPathNode`]s, matching the field/is_root semantics used
/// by [`trace_on_object_graph`].
fn chain_to_nodes(
    graph: &impl Snapshot,
    id_size: usize,
    root_ids: &HashSet<u64>,
    chain: PathChain,
) -> Vec<GcPathNode> {
    chain
        .iter()
        .enumerate()
        .map(|(idx, obj_id)| {
            let is_root = idx == 0 && root_ids.contains(obj_id);
            let class_name = graph
                .object(*obj_id)
                .and_then(|obj| graph.class_name(obj.class_id()))
                .map(str::to_string)
                .unwrap_or_else(|| "<unknown>".into());
            let field = match idx.checked_sub(1) {
                Some(before) => edge_label(graph, chain[before], *obj_id),
                None => is_root.then(|| "ROOT".into()),
            };
            GcPathNode {
                object_id: format_object_id(*obj_id, id_size),
                class_name,
                field,
                is_root,
            }
        })
        .collect()
}

fn parse_object_id(input: &str) -> Option<u64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u64::from_str_radix(hex, 16).ok();
    }
    if trimmed.chars().any(|c| matches!(c, 'A'..='F' | 'a'..='f')) {
        return u64::from_str_radix(trimmed.trim_start_matches("0x"), 16).ok();
    }
    trimmed.parse::<u64>().ok()
}

fn format_object_id(object_id: u64, id_size: usize) -> String {
    let width = id_size * 2;
    format!("0x{object_id:0width$X}")
}

#[cfg(test)]
mod tests {
    use crate::hprof::ObjectGraph;
    use crate::hprof::{
        SUB_CLASS_DUMP as CLASS_DUMP_SUBTAG, SUB_INSTANCE_DUMP as INSTANCE_DUMP_SUBTAG,
        SUB_ROOT_UNKNOWN as ROOT_UNKNOWN, TAG_HEAP_DUMP as HEAP_DUMP_TAG,
    };
    const BASIC_TYPE_OBJECT: u8 = 2;
    use super::*;
    use crate::hprof::{GcRoot, GcRootType, HeapObject, ObjectKind};
    use std::io::Write;
    use tempfile::NamedTempFile;

    const ID_SIZE: usize = 4;

    #[test]
    fn a_path_starts_from_the_lowest_of_equally_near_roots() {
        let mut graph = ObjectGraph::new(8);
        let roots: Vec<u64> = (10..30).collect();
        for &id in &roots {
            add_referrer(&mut graph, id, &[1]);
            graph.gc_roots.push(GcRoot {
                object_id: id,
                root_type: GcRootType::StickyClass,
            });
        }
        add_referrer(&mut graph, 1, &[]);

        let path = find_gc_path_in_graph(&graph, "test", "1", None).unwrap();

        assert_eq!(path.path[0].object_id, format_object_id(10, 8));
    }

    fn add_referrer(graph: &mut ObjectGraph, id: u64, references: &[u64]) {
        graph.objects.insert(
            id,
            HeapObject {
                id,
                class_id: 0,
                shallow_size: 16,
                references: references.to_vec(),
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
    }

    #[test]
    fn paths_past_the_object_budget_are_left_out_and_said_so() {
        let mut graph = ObjectGraph::new(8);
        for root in [10, 11, 12] {
            add_referrer(&mut graph, root, &[1]);
            graph.gc_roots.push(GcRoot {
                object_id: root,
                root_type: GcRootType::StickyClass,
            });
        }
        add_referrer(&mut graph, 1, &[]);
        let roots: HashSet<u64> = HashSet::from([10, 11, 12]);
        let (parents, _) = parents_of_shortest_paths(&graph, &roots, &[1], usize::MAX, ANY);
        // Three paths of two objects each; five objects hold two of them.
        let mut nodes = 5;
        let (paths, truncated) =
            build_paths_from_parents(&graph, 8, &roots, &parents, 1, 10, &mut nodes);
        assert_eq!((paths.len(), truncated, nodes), (2, true, 0));
    }

    #[test]
    fn a_dump_without_the_object_gives_no_path() {
        let mut file = NamedTempFile::new().unwrap();
        write_realistic_hprof(&mut file);

        let request = GcPathRequest {
            heap_path: file.path().display().to_string(),
            object_id: "0xDEADBEEF".into(),
            max_depth: None,
            keep_unreachable: false,
        };

        let message = find_gc_path(&request).unwrap_err().to_string();
        assert!(message.contains("gc_path_object_id_not_found"), "{message}");
    }

    #[test]
    fn traces_real_gc_path_from_heap_dump() {
        let mut file = NamedTempFile::new().unwrap();
        write_realistic_hprof(&mut file);
        let path = file.path().to_path_buf();

        let target_id = 0x3333_3333u64;
        let request = GcPathRequest {
            heap_path: path.display().to_string(),
            object_id: format!("0x{target_id:08X}"),
            max_depth: Some(4),
            keep_unreachable: false,
        };

        let result = find_gc_path(&request).unwrap();
        assert_eq!(result.object_id, format!("0x{target_id:08X}"));
        assert_eq!(result.path.len(), 2);
        assert!(result.path.first().unwrap().is_root);
        assert_eq!(result.path.first().unwrap().class_name, "com.example.Leaky");
        assert_eq!(result.path[1].field.as_deref(), Some("leakyField"));
        assert_eq!(
            result.path.last().unwrap().object_id,
            format!("0x{target_id:08X}")
        );
        // Real path has no provenance markers.
        assert!(
            result.provenance.is_empty(),
            "real path must have empty provenance"
        );
    }

    fn write_minimal_hprof(file: &mut NamedTempFile) {
        file.write_all(b"JAVA PROFILE 1.0.2\0").unwrap();
        file.write_all(&(ID_SIZE as u32).to_be_bytes()).unwrap();
        file.write_all(&0u64.to_be_bytes()).unwrap();
        file.flush().unwrap();
    }

    fn write_realistic_hprof(file: &mut NamedTempFile) {
        write_minimal_hprof(file);
        write_string_record(file, 0x0000_0001, "java/lang/Object");
        write_string_record(file, 0x0000_0002, "com/example/Leaky");
        write_string_record(file, 0x0000_0003, "leakyField");

        write_load_class_record(file, 0x0000_0001, 0x1111_1111, 0x0000_0001);
        write_load_class_record(file, 0x0000_0002, 0x2222_2222, 0x0000_0002);

        let mut heap_payload = Vec::new();
        heap_payload.extend(class_dump_bytes(0x1111_1111, 0, Vec::<(u32, u8)>::new()));
        heap_payload.extend(class_dump_bytes(
            0x2222_2222,
            0x1111_1111,
            vec![(0x0000_0003, BASIC_TYPE_OBJECT)],
        ));
        heap_payload.extend(instance_dump_bytes(0x3333_3333, 0x1111_1111, &[]));
        heap_payload.extend(instance_dump_bytes(
            0x4444_4444,
            0x2222_2222,
            &u32::to_be_bytes(0x3333_3333),
        ));
        heap_payload.extend(root_unknown_bytes(0x4444_4444));

        write_record(file, HEAP_DUMP_TAG, &heap_payload);
        file.flush().unwrap();
    }

    fn write_string_record(file: &mut NamedTempFile, id: u32, value: &str) {
        let mut payload = Vec::new();
        payload.extend_from_slice(&id.to_be_bytes());
        payload.extend_from_slice(value.as_bytes());
        write_record(file, 0x01, &payload);
    }

    fn write_load_class_record(file: &mut NamedTempFile, serial: u32, class_id: u32, name_id: u32) {
        let mut payload = Vec::new();
        payload.extend_from_slice(&serial.to_be_bytes());
        payload.extend_from_slice(&class_id.to_be_bytes());
        payload.extend_from_slice(&0u32.to_be_bytes());
        payload.extend_from_slice(&name_id.to_be_bytes());
        write_record(file, 0x02, &payload);
    }

    fn class_dump_bytes(class_id: u32, super_id: u32, fields: Vec<(u32, u8)>) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.push(CLASS_DUMP_SUBTAG);
        buf.extend_from_slice(&class_id.to_be_bytes());
        buf.extend_from_slice(&0u32.to_be_bytes());
        buf.extend_from_slice(&super_id.to_be_bytes());
        for _ in 0..5 {
            buf.extend_from_slice(&0u32.to_be_bytes());
        }
        let instance_size = (fields
            .iter()
            .map(|(_, ty)| usize::from(crate::hprof::field_value_size(*ty, ID_SIZE as u8).unwrap()))
            .sum::<usize>()) as u32;
        buf.extend_from_slice(&instance_size.to_be_bytes());
        buf.extend_from_slice(&0u16.to_be_bytes());
        buf.extend_from_slice(&0u16.to_be_bytes());
        buf.extend_from_slice(&(fields.len() as u16).to_be_bytes());
        for (name_id, ty) in fields {
            buf.extend_from_slice(&name_id.to_be_bytes());
            buf.push(ty);
        }
        buf
    }

    fn instance_dump_bytes(object_id: u32, class_id: u32, data: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.push(INSTANCE_DUMP_SUBTAG);
        buf.extend_from_slice(&object_id.to_be_bytes());
        buf.extend_from_slice(&0u32.to_be_bytes());
        buf.extend_from_slice(&class_id.to_be_bytes());
        buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
        buf.extend_from_slice(data);
        buf
    }

    fn root_unknown_bytes(object_id: u32) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.push(ROOT_UNKNOWN);
        buf.extend_from_slice(&object_id.to_be_bytes());
        buf
    }

    fn write_record(file: &mut NamedTempFile, tag: u8, payload: &[u8]) {
        file.write_all(&[tag]).unwrap();
        file.write_all(&0u32.to_be_bytes()).unwrap();
        file.write_all(&(payload.len() as u32).to_be_bytes())
            .unwrap();
        file.write_all(payload).unwrap();
    }

    #[test]
    fn find_gc_path_uses_object_graph_path() {
        // Uses the write_realistic_hprof fixture with 4-byte IDs.
        // Root 0x44444444 → 0x33333333 via field "leakyField".
        // The ObjectGraph path should find this real path.
        let mut file = NamedTempFile::new().unwrap();
        write_realistic_hprof(&mut file);

        let target_id = 0x4444_4444u64; // the root itself
        let request = GcPathRequest {
            heap_path: file.path().display().to_string(),
            object_id: format!("0x{target_id:08X}"),
            max_depth: Some(6),
            keep_unreachable: false,
        };

        let result = find_gc_path(&request).unwrap();
        // 0x44444444 is a GC root that exists in objects, so ObjectGraph path
        // should return a single-node root path.
        assert!(!result.path.is_empty());
        assert!(result.path[0].is_root);
        // Real path — no provenance markers
        assert!(
            result.provenance.is_empty(),
            "ObjectGraph-resolved path must have empty provenance"
        );
    }
}
