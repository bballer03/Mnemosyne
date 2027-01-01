//! The rows of merged shortest paths to GC roots. See
//! docs/parity/specs/P2-19-merged-paths.md.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use super::paths::{Grouping, Shortest};
use super::registry::{
    class_object_name, column, Column, ColumnKind, ObjectSet, Row, RowOf, UNKNOWN,
};
use super::CellValue;
use crate::graph::DominatorTree;
use crate::snapshot::Snapshot;

pub(super) const OBJECT_COLUMNS: &[Column] = &[
    column("address", ColumnKind::Address, false),
    column("class", ColumnKind::Text, false),
    column("referenced_objects", ColumnKind::Count, true),
    column("shallow_size", ColumnKind::Bytes, true),
    column("referenced_shallow_size", ColumnKind::Bytes, true),
    column("retained_size", ColumnKind::Bytes, false),
];

pub(super) const CLASS_COLUMNS: &[Column] = &[
    column("class", ColumnKind::Text, false),
    column("objects", ColumnKind::Count, false),
    column("referenced_objects", ColumnKind::Count, true),
    column("referenced_shallow_size", ColumnKind::Bytes, true),
];

/// An object, with how many of the set are reached through it and their
/// shallow size.
type Reached = (u32, (u32, u64));

/// A result: the paths, and how their rows are made.
#[derive(Debug)]
pub(super) struct Merge {
    pub tree: Arc<Shortest>,
    pub grouping: Grouping,
}

/// What one row stands for.
#[derive(Debug)]
pub(super) struct Place {
    /// Its objects, ascending.
    pub nodes: Vec<u32>,
    /// For each, how many of the set are reached through it from here, and
    /// their shallow size.
    through: Vec<(u32, u64)>,
    /// How far its objects are from the set's, where the set is at the top.
    depth: u32,
}

impl Merge {
    /// The rows at the top.
    pub(super) fn top(
        self: &Arc<Self>,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
    ) -> Vec<Row> {
        let nodes: Vec<Reached> = match self.grouping {
            Grouping::ObjectsByClass => (0..snapshot.object_ids().0.len() as u32)
                .filter(|&n| self.tree.is_member(n))
                .map(|n| (n, (1, snapshot.shallow_size(n))))
                .collect(),
            _ => self
                .tree
                .roots()
                .iter()
                .map(|&n| (n, self.tree.through(n)))
                .collect(),
        };
        self.rows(snapshot, dominator, nodes, 0)
    }

    pub(super) fn rows_under(
        self: &Arc<Self>,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
        place: &Place,
    ) -> Vec<Row> {
        let nodes = match self.grouping {
            // Several objects of a place can have the same one above.
            Grouping::ObjectsByClass => {
                let mut above: HashMap<u32, (u32, u64)> = HashMap::new();
                for (&node, &(count, bytes)) in place.nodes.iter().zip(&place.through) {
                    if let Some(parent) = self.tree.parent(node) {
                        let sum = above.entry(parent).or_default();
                        sum.0 += count;
                        sum.1 += bytes;
                    }
                }
                above.into_iter().collect()
            }
            _ => place
                .nodes
                .iter()
                .flat_map(|&node| self.tree.children(node))
                .map(|&n| (n, self.tree.through(n)))
                .collect(),
        };
        self.rows(snapshot, dominator, nodes, place.depth + 1)
    }

    pub(super) fn has_rows_under(&self, place: &Place) -> bool {
        place.nodes.iter().any(|&node| match self.grouping {
            Grouping::ObjectsByClass => self.tree.parent(node).is_some(),
            _ => !self.tree.children(node).is_empty(),
        })
    }

    /// The objects of the set whose path goes through the row.
    pub(super) fn referenced(&self, place: &Place) -> ObjectSet {
        let mut found = Vec::new();
        // Each object with how far under the place it is.
        let mut waiting: Vec<(u32, u32)> = place.nodes.iter().map(|&node| (node, 0)).collect();
        while let Some((node, below)) = waiting.pop() {
            // With the set at the top, its objects are exactly `depth` under.
            let from_set = self.grouping == Grouping::ObjectsByClass;
            if self.tree.is_member(node) && (!from_set || below == place.depth) {
                found.push(node);
            }
            if !from_set || below < place.depth {
                waiting.extend(self.tree.children(node).iter().map(|&n| (n, below + 1)));
            }
        }
        ObjectSet::new(found)
    }

    /// One row for each object or class of `nodes`, those that reach the most
    /// of the set first.
    fn rows(
        self: &Arc<Self>,
        snapshot: &impl Snapshot,
        dominator: &DominatorTree,
        mut nodes: Vec<Reached>,
        depth: u32,
    ) -> Vec<Row> {
        nodes.sort_unstable_by_key(|&(node, _)| node);
        let make = |nodes: Vec<Reached>| {
            let (nodes, through) = nodes.into_iter().unzip();
            RowOf::Merged(
                Arc::clone(self),
                Arc::new(Place {
                    nodes,
                    through,
                    depth,
                }),
            )
        };
        let int = |value: u64| CellValue::Int(value as i64);
        let ids = snapshot.object_ids().0;
        if self.grouping == Grouping::Roots {
            nodes.sort_by_key(|&(_, (count, _))| Reverse(count));
            return nodes
                .into_iter()
                .map(|(node, (count, bytes))| {
                    let id = ids[node as usize];
                    let name = match snapshot.class(id) {
                        Some(class) => class_object_name(class),
                        None => snapshot
                            .class_name(snapshot.class_of(node))
                            .unwrap_or(UNKNOWN)
                            .to_string(),
                    };
                    Row {
                        cells: vec![
                            CellValue::Id(id),
                            CellValue::Str(name),
                            int(count.into()),
                            int(snapshot.shallow_size(node)),
                            int(bytes),
                            int(dominator.retained_size(id)),
                        ],
                        of: make(vec![(node, (count, bytes))]),
                    }
                })
                .collect();
        }
        let mut classes: HashMap<u64, Vec<Reached>> = HashMap::new();
        for node in nodes {
            classes
                .entry(snapshot.class_of(node.0))
                .or_default()
                .push(node);
        }
        let mut rows: Vec<(Reverse<u64>, &str, u32, Row)> = classes
            .into_iter()
            .map(|(class, nodes)| {
                let (count, bytes) = nodes.iter().fold((0, 0), |sum, &(_, through)| {
                    (sum.0 + u64::from(through.0), sum.1 + through.1)
                });
                let name = snapshot.class_name(class).unwrap_or(UNKNOWN);
                let cells = vec![
                    CellValue::Str(name.to_string()),
                    int(nodes.len() as u64),
                    int(count),
                    int(bytes),
                ];
                let first = nodes[0].0;
                let row = Row {
                    cells,
                    of: make(nodes),
                };
                (Reverse(count), name, first, row)
            })
            .collect();
        rows.sort_by(|a, b| (&a.0, a.1, a.2).cmp(&(&b.0, b.1, b.2)));
        rows.into_iter().map(|row| row.3).collect()
    }
}
