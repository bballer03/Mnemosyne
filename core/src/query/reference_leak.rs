//! Reference leaks: a referent that its own reference keeps alive, so that it
//! is never cleared. See docs/parity/specs/P3-07-reference-leak.md.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use super::leaks::{Heap, Paths};
use super::registry::{column, Column, ColumnKind, ObjectSet, Row, RowOf, Section};
use super::CellValue;
use crate::graph::DominatorTree;
use crate::hprof::ClassId;
use crate::operation::{stop_asked, walk, OperationPhase};
use crate::snapshot::Snapshot;

/// The paths tried from each referent to the GC roots.
pub(super) const MAX_PATHS: usize = 100;
/// The references whose path is shown one by one.
const EXAMPLES: usize = 5;

pub(super) const COLUMNS: &[Column] = &[
    column("name", ColumnKind::Text, false),
    column("address", ColumnKind::Address, false),
    column("objects", ColumnKind::Count, false),
    column("referents", ColumnKind::Count, false),
    column("referent_shallow_size", ColumnKind::Bytes, false),
];

/// The shortest paths from the GC roots to all leaking referents.
#[derive(Debug)]
pub(super) struct Merged {
    below: HashMap<u32, Vec<u32>>,
    /// For each object on a path: the referents reached through it, and their
    /// shallow size.
    through: HashMap<u32, (u64, u64)>,
    /// With one referent the places are objects, else classes.
    single: bool,
}

impl Merged {
    pub(super) fn has_rows_under(&self, nodes: &[u32]) -> bool {
        nodes.iter().any(|node| self.below.contains_key(node))
    }

    pub(super) fn rows_under(
        &self,
        snapshot: &impl Snapshot,
        this: &Arc<Self>,
        nodes: &[u32],
    ) -> Vec<Row> {
        let below = nodes.iter().filter_map(|node| self.below.get(node));
        self.rows(snapshot, this, below.flatten().copied())
    }

    /// One row for each class of `nodes`, the most referents first.
    fn rows(
        &self,
        snapshot: &impl Snapshot,
        this: &Arc<Self>,
        nodes: impl Iterator<Item = u32>,
    ) -> Vec<Row> {
        let mut places: HashMap<(ClassId, Option<u32>), Vec<u32>> = HashMap::new();
        for node in nodes {
            let key = (snapshot.class_of(node), self.single.then_some(node));
            places.entry(key).or_default().push(node);
        }
        let ids = snapshot.object_ids();
        let mut rows: Vec<(Reverse<u64>, String, u32, Row)> = places
            .into_iter()
            .map(|((class, object), mut nodes)| {
                nodes.sort_unstable();
                let (referents, shallow) = nodes.iter().fold((0, 0), |sum, node| {
                    let through = self.through[node];
                    (sum.0 + through.0, sum.1 + through.1)
                });
                let name = snapshot.class_name(class).unwrap_or("<unknown>");
                let cells = vec![
                    CellValue::Str(name.to_string()),
                    object.map_or(CellValue::Null, |n| CellValue::Id(ids.0[n as usize])),
                    int(nodes.len() as u64),
                    int(referents),
                    int(shallow),
                ];
                let first = nodes[0];
                let row = Row {
                    cells,
                    of: RowOf::Paths(Arc::clone(this), Arc::new(nodes)),
                };
                (Reverse(referents), name.to_string(), first, row)
            })
            .collect();
        rows.sort_by(|a, b| (&a.0, &a.1, a.2).cmp(&(&b.0, &b.1, b.2)));
        rows.into_iter().map(|row| row.3).collect()
    }
}

fn int(value: u64) -> CellValue {
    CellValue::Int(value as i64)
}

/// A path from a GC root to `referent` that goes through `reference`, if one of
/// the first `max_paths` shortest paths does. `skipped` says whether a
/// reference from one object to another does not count.
fn path_through<S: Snapshot>(
    heap: &Heap<'_, S>,
    roots: &HashSet<u32>,
    (reference, referent): (u32, u32),
    max_paths: usize,
    mut skipped: impl FnMut(u32, u32) -> bool,
) -> Option<Vec<u32>> {
    let snapshot = heap.snapshot;
    // A referent that is a root is its own shortest path.
    if roots.contains(&referent) {
        return (referent == reference).then(|| vec![referent]);
    }
    // Each object with the next one towards the referent, and whether that way
    // goes through the reference. A root is not among them: each of its
    // references towards the referent ends a path of its own.
    let mut seen = HashMap::from([(referent, (referent, referent == reference))]);
    let mut queue = VecDeque::from([referent]);
    let mut paths = 0;
    while let Some(to) = queue.pop_front() {
        if stop_asked() {
            break;
        }
        let through = seen[&to].1;
        for &from in snapshot.inbound_numbers(to) {
            if seen.contains_key(&from) || skipped(from, to) {
                continue;
            }
            if !roots.contains(&from) {
                seen.insert(from, (to, through || from == reference));
                queue.push_back(from);
                continue;
            }
            if through || from == reference {
                let mut path = vec![from, to];
                let mut at = to;
                while at != referent {
                    at = seen[&at].0;
                    path.push(at);
                }
                return Some(path);
            }
            paths += 1;
            if paths == max_paths {
                return None;
            }
        }
    }
    None
}

/// The references, out of `references` with their referents, that reach their
/// referent other than through a GC root: no path to another referent can go
/// through its reference. A search from the referent finds this too, but one
/// for every reference is slow, and here one pass serves 64 of them.
fn reaching<S: Snapshot>(
    snapshot: &S,
    roots: &HashSet<u32>,
    references: &[(u32, u32)],
    mut skipped: impl FnMut(u32, u32) -> bool,
) -> Vec<(u32, u32)> {
    let mut found = Vec::new();
    // For each object, which of the batch's referents it reaches.
    let mut mask = vec![0u64; snapshot.object_ids().0.len()];
    for batch in references.chunks(u64::BITS as usize) {
        mask.fill(0);
        let mut queue = VecDeque::new();
        for (bit, &(_, referent)) in batch.iter().enumerate() {
            mask[referent as usize] |= 1 << bit;
            if !roots.contains(&referent) {
                queue.push_back(referent);
            }
        }
        while let Some(to) = queue.pop_front() {
            if stop_asked() {
                return found;
            }
            for &from in snapshot.inbound_numbers(to) {
                let new = mask[to as usize] & !mask[from as usize];
                if new != 0 && !skipped(from, to) {
                    mask[from as usize] |= new;
                    // A path ends at a root.
                    if !roots.contains(&from) {
                        queue.push_back(from);
                    }
                }
            }
        }
        found.extend(
            batch
                .iter()
                .enumerate()
                .filter(|&(bit, &(reference, _))| mask[reference as usize] & (1 << bit) != 0)
                .map(|(_, &pair)| pair),
        );
    }
    found
}

/// The rows: what was checked, the first examples, and the merged paths.
/// `max_paths` are tried from each referent.
pub(super) fn table<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
    input: &ObjectSet,
    max_paths: usize,
) -> Vec<Row> {
    let heap = Heap::new(snapshot, dominator);
    let mut is_reference = HashMap::new();
    // The references of the input, each with its referent if it has one.
    let checked: Vec<u32> = input
        .numbers()
        .iter()
        .copied()
        .filter(|&number| {
            let class = snapshot.class_of(number);
            *is_reference
                .entry(class)
                .or_insert_with(|| heap.extends(class, "java.lang.ref.Reference"))
        })
        .collect();
    let references: Vec<(u32, u32)> = checked
        .iter()
        .filter_map(|&number| Some((number, heap.weak_referent(number)?.0)))
        .collect();
    // The `referent` of the selected references' classes keeps nothing alive.
    let classes: HashSet<ClassId> = references
        .iter()
        .map(|&(reference, _)| snapshot.class_of(reference))
        .collect();
    let mut referents: HashMap<u32, Option<u32>> = HashMap::new();
    let mut skipped = |from: u32, to: u32| {
        classes.contains(&snapshot.class_of(from))
            && *referents.entry(from).or_insert_with(|| {
                heap.weak_referent(from)
                    .filter(|&(_, held)| !held)
                    .map(|(referent, _)| referent)
            }) == Some(to)
    };
    let roots: HashSet<u32> = snapshot
        .root_object_ids()
        .filter_map(|id| snapshot.number_of(id))
        .collect();

    let mut leaking = Vec::new();
    let mut examples = Vec::new();
    let candidates = reaching(snapshot, &roots, &references, &mut skipped);
    for &(reference, referent) in walk(OperationPhase::Analyzing, "references", candidates.iter()) {
        if let Some(path) = path_through(
            &heap,
            &roots,
            (reference, referent),
            max_paths,
            &mut skipped,
        ) {
            leaking.push(referent);
            if examples.len() < EXAMPLES {
                examples.push((reference, referent, path));
            }
        }
    }
    leaking.sort_unstable();
    leaking.dedup();

    let shallow = |number: u32| snapshot.shallow_size(number);
    let row = |name: String, at: Option<u32>, objects: u64, of: RowOf| Row {
        cells: vec![
            CellValue::Str(name),
            at.map_or(CellValue::Null, |n| CellValue::Id(heap.id(n))),
            int(objects),
            CellValue::Null,
            CellValue::Null,
        ],
        of,
    };
    let section = |what: &str, set: Vec<u32>, rows: Vec<Row>| {
        RowOf::Section(Arc::new(Section {
            what: what.to_string(),
            set: ObjectSet::new(set),
            rows,
        }))
    };
    let total: u64 = leaking.iter().map(|&number| shallow(number)).sum();
    let summary = |mut row: Row| {
        row.cells[3] = int(leaking.len() as u64);
        row.cells[4] = int(total);
        row
    };

    let name = if leaking.is_empty() {
        "no strong paths to the referents of the references checked"
    } else {
        "references checked"
    };
    let mut rows = vec![summary(row(
        name.to_string(),
        None,
        checked.len() as u64,
        section("references checked", checked, Vec::new()),
    ))];
    for (at, (reference, referent, path)) in examples.into_iter().enumerate() {
        let steps = path
            .iter()
            .map(|&number| {
                let mut step = row(
                    heap.label(number),
                    Some(number),
                    1,
                    RowOf::Node(number, Arc::default()),
                );
                if number == referent {
                    step.cells[3] = int(1);
                    step.cells[4] = int(shallow(referent));
                }
                step
            })
            .collect();
        let mut example = row(
            format!("example {}: {}", at + 1, heap.label(reference)),
            Some(reference),
            1,
            section(
                "a reference and its referent",
                vec![reference, referent],
                steps,
            ),
        );
        example.cells[3] = int(1);
        example.cells[4] = int(shallow(referent));
        rows.push(example);
    }
    if !leaking.is_empty() {
        let targets = leaking.iter().copied().collect();
        let tree = heap.search_without(&targets, &mut skipped, || {});
        let Paths {
            roots,
            below,
            through,
        } = heap.paths(&leaking, &tree, shallow);
        let merged = Arc::new(Merged {
            below,
            through,
            single: leaking.len() == 1,
        });
        let level = merged.rows(snapshot, &merged, roots.into_iter());
        rows.push(summary(row(
            "paths to all leaking referents".to_string(),
            None,
            leaking.len() as u64,
            section("the leaking referents", leaking.clone(), level),
        )));
    }
    rows
}
