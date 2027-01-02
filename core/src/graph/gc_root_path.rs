use crate::operation::stop_asked;
use crate::snapshot::{ObjectIds, Snapshot};
use std::collections::{HashMap, VecDeque};

use crate::hprof::{GcRootKind, GcRootType, ObjectId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcRootPath {
    pub root_kind: GcRootKind,
    pub frames: Vec<ObjectId>,
}

pub fn shortest_gc_root_path(
    graph: &impl Snapshot,
    target: ObjectId,
    max_depth: usize,
) -> Option<GcRootPath> {
    GcRootPathIndex::new(graph).shortest_gc_root_path(target, max_depth)
}

/// One breadth-first pass from all GC roots at once, so that any number of
/// paths can be read without walking the graph again.
#[derive(Debug, Clone, Default)]
pub(crate) struct GcRootPathIndex {
    /// The addresses of the objects, by object number.
    ids: ObjectIds,
    /// The previous object on a shortest path, by object number: the object
    /// itself for a root, [`NO_PARENT`] when no root reaches it.
    parents: Vec<u32>,
    gc_roots: HashMap<ObjectId, GcRootKind>,
}

const NO_PARENT: u32 = u32::MAX;

impl GcRootPathIndex {
    pub(crate) fn new(graph: &impl Snapshot) -> Self {
        let gc_roots = build_gc_root_lookup(graph);
        let ids = graph.object_ids();
        let mut parents = vec![NO_PARENT; ids.0.len()];
        // In address order, so that the choice between equally short paths is
        // stable. A root without an object leads nowhere.
        let mut queue: Vec<u32> = gc_roots
            .keys()
            .filter_map(|&id| graph.number_of(id))
            .collect();
        queue.sort_unstable();
        for &root in &queue {
            parents[root as usize] = root;
        }
        let mut queue = VecDeque::from(queue);

        while let Some(current) = queue.pop_front() {
            if stop_asked() {
                break;
            }
            for reference in graph.outgoing_numbers(current) {
                let parent = &mut parents[reference as usize];
                if *parent == NO_PARENT {
                    *parent = current;
                    queue.push_back(reference);
                }
            }
        }

        Self {
            ids,
            parents,
            gc_roots,
        }
    }

    /// Whether a path leads from a root to `target`.
    pub(crate) fn is_reached(&self, target: ObjectId) -> bool {
        self.gc_roots.contains_key(&target)
            || self
                .number(target)
                .is_some_and(|number| self.parents[number] != NO_PARENT)
    }

    /// The path from a root to `target`, or `None` when there is no path of at
    /// most `max_depth` objects.
    pub(crate) fn shortest_gc_root_path(
        &self,
        target: ObjectId,
        max_depth: usize,
    ) -> Option<GcRootPath> {
        let mut frames = vec![target];
        let mut current = target;
        loop {
            if frames.len() > max_depth {
                return None;
            }
            if let Some(&root_kind) = self.gc_roots.get(&current) {
                frames.reverse();
                return Some(GcRootPath { root_kind, frames });
            }
            let parent = self.parents[self.number(current)?];
            current = *self.ids.0.get(parent as usize)?;
            frames.push(current);
        }
    }

    pub(crate) fn is_gc_root(&self, object_id: ObjectId) -> bool {
        self.gc_roots.contains_key(&object_id)
    }

    fn number(&self, id: ObjectId) -> Option<usize> {
        self.ids.0.binary_search(&id).ok()
    }
}

fn build_gc_root_lookup(graph: &impl Snapshot) -> HashMap<ObjectId, GcRootKind> {
    let mut lookup = HashMap::new();
    for root in graph.root_records() {
        lookup
            .entry(root.object_id)
            .or_insert_with(|| gc_root_kind(root.root_type.clone()));
    }
    lookup
}

/// Classify a raw [`GcRootType`] into its simplified [`GcRootKind`]
/// discriminant (drops per-root-record fields like `thread_serial`/`frame`,
/// keeping only "what kind of root is this"). `pub(crate)` (rather than
/// private) specifically so `core::workflow::tune_gc`'s `root_kind_breakdown`
/// step (M11 Slice 11.B) can group `ObjectGraph::gc_roots` by kind using the
/// exact same classification this module already uses for GC-root-path
/// lookups, instead of duplicating this match arm a second time.
pub(crate) fn gc_root_kind(root_type: GcRootType) -> GcRootKind {
    match root_type {
        GcRootType::JniGlobal => GcRootKind::JniGlobal,
        GcRootType::JniLocal { .. } => GcRootKind::JniLocal,
        GcRootType::JavaFrame { .. } => GcRootKind::JavaFrame,
        GcRootType::NativeStack { .. } => GcRootKind::NativeStack,
        GcRootType::StickyClass => GcRootKind::StickyClass,
        GcRootType::ThreadBlock { .. } => GcRootKind::ThreadBlock,
        GcRootType::MonitorUsed => GcRootKind::MonitorUsed,
        GcRootType::ThreadObject { .. } => GcRootKind::ThreadObject,
        GcRootType::Unreachable => GcRootKind::Unreachable,
        GcRootType::Unknown(_) => GcRootKind::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hprof::{ClassInfo, GcRoot, GcRootType, HeapObject, ObjectGraph, ObjectKind};

    fn add_class(
        graph: &mut ObjectGraph,
        class_id: u64,
        super_class_id: u64,
        name: &str,
        instance_size: u32,
    ) {
        graph.classes.insert(
            class_id,
            ClassInfo {
                class_obj_id: class_id,
                super_class_id,
                class_loader_id: 0,
                instance_size,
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

    fn add_root(graph: &mut ObjectGraph, object_id: u64, root_type: GcRootType) {
        graph.gc_roots.push(GcRoot {
            object_id,
            root_type,
        });
    }

    fn synthetic_graph() -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        add_class(&mut graph, 0x100, 0, "java.lang.Object", 8);
        add_class(&mut graph, 0x200, 0x100, "com.example.Root", 16);
        add_class(&mut graph, 0x300, 0x100, "com.example.Middle", 24);
        add_class(&mut graph, 0x400, 0x100, "com.example.Target", 24);
        add_class(&mut graph, 0x500, 0x100, "com.example.Unreachable", 24);

        add_object(&mut graph, 1, 0x200, 16, &[2]);
        add_object(&mut graph, 2, 0x300, 24, &[3]);
        add_object(&mut graph, 3, 0x400, 32, &[]);
        add_object(&mut graph, 99, 0x500, 32, &[]);
        add_root(&mut graph, 1, GcRootType::StickyClass);
        graph
    }

    #[test]
    fn shortest_gc_root_path_finds_known_path_in_synthetic_graph() {
        let graph = synthetic_graph();

        let path = shortest_gc_root_path(&graph, 3, 8).expect("path should exist");

        assert_eq!(path.root_kind, GcRootKind::StickyClass);
        assert_eq!(path.frames, vec![1, 2, 3]);
    }

    #[test]
    fn shortest_gc_root_path_returns_none_for_unreachable() {
        let graph = synthetic_graph();

        assert_eq!(shortest_gc_root_path(&graph, 99, 8), None);
    }

    #[test]
    fn a_thread_local_is_reached_through_its_thread() {
        let mut graph = synthetic_graph();
        graph.change_object(1, |object| object.references.push(3));
        add_root(
            &mut graph,
            3,
            GcRootType::JavaFrame {
                thread_serial: 7,
                frame: 0,
            },
        );
        add_root(
            &mut graph,
            1,
            GcRootType::ThreadObject {
                thread_serial: 7,
                stack_trace_serial: 0,
            },
        );

        let path = shortest_gc_root_path(&graph, 3, 8).expect("path should exist");

        assert_eq!(path.frames, vec![1, 3]);
    }

    #[test]
    fn shortest_gc_root_path_respects_max_depth() {
        let graph = synthetic_graph();

        assert_eq!(shortest_gc_root_path(&graph, 3, 2), None);
        assert!(shortest_gc_root_path(&graph, 3, 3).is_some());
    }

    #[test]
    fn a_query_reads_paths_longer_than_32_references() {
        let mut graph = synthetic_graph();
        graph.change_object(3, |object| object.references.push(5000));
        for id in 5000..5040 {
            add_object(&mut graph, id, 0x300, 24, &[id + 1]);
        }
        add_object(&mut graph, 5040, 0x500, 32, &[]);
        let dom = crate::graph::build_dominator_tree(&graph);
        let query = crate::query::parse_query(
            "SELECT @gcRootPath FROM \"com.example.Unreachable\" WHERE @objectAddress = \"0x000013B0\"",
        )
        .unwrap();

        let result = crate::query::execute_query(&query, &graph, Some(&dom)).unwrap();

        let crate::query::CellValue::Str(path) = &result.rows[0][0] else {
            panic!("no path: {:?}", result.rows);
        };
        assert_eq!(path.split(" -> ").count(), 1 + 44);
        assert_eq!(result.paths_cut, 0);
    }

    #[test]
    fn a_query_cuts_the_middle_of_a_long_path_unless_asked_for_all_of_it() {
        let mut graph = synthetic_graph();
        graph.change_object(3, |object| object.references.push(5000));
        for id in 5000..5100 {
            add_object(&mut graph, id, 0x300, 24, &[id + 1]);
        }
        add_object(&mut graph, 5100, 0x500, 32, &[]);
        let dom = crate::graph::build_dominator_tree(&graph);
        let statement = crate::query::parse_query_statement(
            "SELECT @gcRootPath FROM \"com.example.Unreachable\" WHERE @objectAddress = \"0x000013EC\"",
        )
        .unwrap();
        let crate::query::QueryStatement::Single(query) = &statement else {
            panic!("one query");
        };
        let text = |result: &crate::query::QueryResult| match &result.rows[0][0] {
            crate::query::CellValue::Str(path) => path.clone(),
            other => panic!("no path: {other:?}"),
        };

        let cut = crate::query::execute_query(query, &graph, Some(&dom)).unwrap();
        let full = crate::query::execute_query_with_full_paths(query, &graph, Some(&dom)).unwrap();

        assert_eq!(text(&full).split(" -> ").count(), 1 + 104);
        assert!(text(&cut).contains(" -> [44 of 104 objects omitted] -> "));
        assert_eq!(text(&cut).split(" -> ").count(), 1 + 60 + 1);
        assert_eq!((cut.paths_cut, full.paths_cut), (1, 0));
        assert!(cut.cut_note().is_some() && full.cut_note().is_none());

        // A caller that writes rows out gets the same ones, made as it goes.
        let Ok(crate::query::Answer::Rows(rows)) =
            crate::query::answer_query(&statement, &graph, Some(&dom), true)
        else {
            panic!("full paths are not held as a whole result");
        };
        let mut written = Vec::new();
        rows.write(&mut written, |row, out| match &row[0] {
            crate::query::CellValue::Str(path) => out.extend_from_slice(path.as_bytes()),
            other => panic!("no path: {other:?}"),
        })
        .unwrap();
        assert_eq!(written, text(&full).into_bytes());
    }
}
