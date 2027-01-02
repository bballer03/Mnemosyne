//! Leak suspects: what holds most of the heap, where it piles up and why it is
//! alive. See docs/parity/specs/P3-01-02-leak-suspects.md.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use regex::Regex;

use super::registry::{ObjectSet, Row, RowOf, Section};
use super::CellValue;
use crate::graph::DominatorTree;
use crate::hprof::{ClassId, FieldValue};
use crate::operation::stop_asked;
use crate::snapshot::Snapshot;

/// The share of the heap, in percent, above which a suspect is one.
pub(crate) const FIND_LEAKS_THRESHOLD: u32 = 20;

/// A child is followed while it keeps this much of its parent, in tenths.
const BIG_DROP_TENTHS: u64 = 7;
/// A drop loses more than this percent of the heap to its largest child.
const DROP_PERCENT: u64 = 1;
/// The classes that are not named as the owner of a big drop.
pub(crate) const SKIP_PATTERN: &str = r"java\..*|javax\..*|com\.sun\..*|sun\..*|jdk\..*";
/// Dominator tree steps after which there is no accumulation point.
const MAX_STEPS: usize = 1000;
const NONE: u32 = u32::MAX;

struct Suspect {
    /// Object numbers: one, or all of a class.
    members: Vec<u32>,
    /// The class of a group; `None` for a single object.
    group: Option<ClassId>,
    retained: u64,
    point: Option<u32>,
}

/// Shortest paths from the GC roots to some objects, merged.
pub(super) struct Paths {
    /// Objects on the paths that start them, in the order searched.
    pub(super) roots: Vec<u32>,
    /// The next objects on the paths.
    pub(super) below: HashMap<u32, Vec<u32>>,
    /// For each object on a path: the targets reached through it, and the sum
    /// of their weights, such as retained sizes.
    pub(super) through: HashMap<u32, (u64, u64)>,
}

pub(super) struct Heap<'a, S> {
    pub(super) snapshot: &'a S,
    dominator: &'a DominatorTree,
    ids: crate::snapshot::ObjectIds,
    /// The sum of all reachable objects' shallow sizes.
    total: u64,
}

impl<'a, S: Snapshot> Heap<'a, S> {
    pub(super) fn new(snapshot: &'a S, dominator: &'a DominatorTree) -> Self {
        let total = dominator
            .children(0)
            .iter()
            .map(|&node| dominator.retained_sizes_by_number()[node as usize - 1])
            .sum();
        Self {
            snapshot,
            dominator,
            ids: snapshot.object_ids(),
            total,
        }
    }

    pub(super) fn id(&self, number: u32) -> u64 {
        self.ids.0[number as usize]
    }

    fn retained(&self, number: u32) -> u64 {
        self.dominator.retained_sizes_by_number()[number as usize]
    }

    /// What `number` dominates immediately, largest retained first.
    fn dominated(&self, number: u32) -> impl Iterator<Item = u32> + '_ {
        self.dominator
            .children(number + 1)
            .iter()
            .map(|&node| node - 1)
    }

    fn is_class_object(&self, number: u32) -> bool {
        self.snapshot.class(self.id(number)).is_some()
    }

    pub(super) fn class_name(&self, class: ClassId) -> &str {
        self.snapshot.class_name(class).unwrap_or("<unknown>")
    }

    fn class_name_of(&self, number: u32) -> &str {
        self.class_name(self.snapshot.class_of(number))
    }

    /// The class itself for a class object, else the object's class.
    fn own_name(&self, number: u32) -> &str {
        match self.snapshot.class(self.id(number)) {
            Some(class) => class.name.as_deref().unwrap_or("<unknown>"),
            None => self.class_name_of(number),
        }
    }

    /// `class X` or `X`, with the address.
    fn name(&self, number: u32) -> String {
        let kind = if self.is_class_object(number) {
            "class "
        } else {
            ""
        };
        format!(
            "{kind}{} @ 0x{:08X}",
            self.own_name(number),
            self.id(number)
        )
    }

    pub(super) fn extends(&self, class: ClassId, name: &str) -> bool {
        let mut current = class;
        // Bounded: a damaged dump can name a class as its own superclass.
        for _ in 0..=self.snapshot.class_count() {
            match self.snapshot.class(current) {
                Some(info) if info.name.as_deref() == Some(name) => return true,
                Some(info) => current = info.super_class_id,
                None => break,
            }
        }
        false
    }

    /// The referent of a reference, unless another field holds it too.
    fn excluded(&self, number: u32, references: &mut HashMap<ClassId, bool>) -> Option<u32> {
        let class = self.snapshot.class_of(number);
        let is_reference = *references
            .entry(class)
            .or_insert_with(|| self.extends(class, "java.lang.ref.Reference"));
        if !is_reference {
            return None;
        }
        self.weak_referent(number)
            .filter(|&(_, held)| !held)
            .map(|(referent, _)| referent)
    }

    /// The `referent` of `number`, and whether another field holds it too.
    pub(super) fn weak_referent(&self, number: u32) -> Option<(u32, bool)> {
        let object = self.snapshot.object(self.id(number))?;
        let fields = self.snapshot.fields(object);
        let target = |value: &FieldValue| match value {
            FieldValue::ObjectRef(Some(id)) => self.snapshot.number_of(*id),
            _ => None,
        };
        let referent = fields
            .iter()
            .find(|(name, _)| name == "referent")
            .and_then(|(_, value)| target(value))?;
        // Another field may hold the same object.
        let held = fields
            .iter()
            .any(|(name, value)| name != "referent" && target(value) == Some(referent));
        Some((referent, held))
    }

    /// The breadth-first tree of the heap from the GC roots, without what
    /// keeps nothing alive: referents and, from the JVM's list of objects to
    /// finalize, all of it. See [`Self::search_without`].
    fn search(&self, targets: &HashSet<u32>, exclude: bool) -> (Vec<u32>, Vec<u32>) {
        if !exclude {
            return self.search_without(targets, |_, _| false, || {});
        }
        let finalizer_class = self
            .snapshot
            .classes()
            .find(|class| class.name.as_deref() == Some("java.lang.ref.Finalizer"))
            .and_then(|class| self.snapshot.number_of(class.class_obj_id));
        let mut references = HashMap::new();
        let mut last = (NONE, None);
        self.search_without(
            targets,
            |from, to| {
                if last.0 != from {
                    last = (from, self.excluded(from, &mut references));
                }
                // The static `unfinalized` is the only Finalizer the class holds.
                last.1 == Some(to)
                    || Some(from) == finalizer_class
                        && self.class_name_of(to) == "java.lang.ref.Finalizer"
            },
            || {},
        )
    }

    /// The breadth-first tree of the heap from the GC roots, as the order of
    /// the objects reached and each one's parent (a root's is itself), not
    /// following the references `skip` names. Stops once all `targets` are
    /// reached.
    pub(super) fn search_without(
        &self,
        targets: &HashSet<u32>,
        mut skip: impl FnMut(u32, u32) -> bool,
        // Called for each object whose references have been looked at.
        mut done: impl FnMut(),
    ) -> (Vec<u32>, Vec<u32>) {
        let mut parent = vec![NONE; self.ids.0.len()];
        let mut roots: Vec<u32> = self
            .snapshot
            .root_object_ids()
            .filter_map(|id| self.snapshot.number_of(id))
            .collect();
        roots.sort_unstable();
        let mut order = roots;
        let mut left = targets.len();
        for &root in &order {
            parent[root as usize] = root;
            left -= usize::from(targets.contains(&root));
        }
        let (mut next, mut level_end) = (0, order.len());
        while next < order.len() && left > 0 && !stop_asked() {
            // Each level is taken in address order, so an object's parent is the
            // lowest of those equally near a root. MAT picks the same.
            if next == level_end {
                order[next..].sort_unstable();
                level_end = order.len();
            }
            let from = order[next];
            next += 1;
            for to in self.snapshot.outgoing_numbers(from) {
                if parent[to as usize] != NONE || skip(from, to) {
                    continue;
                }
                parent[to as usize] = from;
                order.push(to);
                left -= usize::from(targets.contains(&to));
            }
            done();
        }
        (order, parent)
    }

    /// The paths of a search to `members`, merged. `weight` is what each adds.
    pub(super) fn paths(
        &self,
        members: &[u32],
        (order, parent): &(Vec<u32>, Vec<u32>),
        weight: impl Fn(u32) -> u64,
    ) -> Paths {
        let targets: HashSet<u32> = members.iter().copied().collect();
        let mut through: HashMap<u32, (u64, u64)> = HashMap::new();
        let (mut roots, mut below) = (Vec::new(), HashMap::<u32, Vec<u32>>::new());
        // Children come after their parents, so backwards every sum is whole.
        for &number in order.iter().rev() {
            let mut sum = through.get(&number).copied().unwrap_or_default();
            if targets.contains(&number) {
                sum.0 += 1;
                sum.1 += weight(number);
                through.insert(number, sum);
            }
            if sum.0 == 0 {
                continue;
            }
            let above = parent[number as usize];
            if above == number {
                roots.push(number);
            } else {
                below.entry(above).or_default().push(number);
                let total = through.entry(above).or_default();
                total.0 += sum.0;
                total.1 += sum.1;
            }
        }
        roots.reverse();
        below.values_mut().for_each(|nodes| nodes.reverse());
        Paths {
            roots,
            below,
            through,
        }
    }

    /// The point under one object: down the largest child while it keeps
    /// enough of its parent.
    fn single_point(&self, suspect: u32) -> Option<u32> {
        let mut at = suspect;
        for _ in 0..=MAX_STEPS {
            match self.dominated(at).next() {
                Some(child) if self.retained(child) * 10 >= self.retained(at) * BIG_DROP_TENTHS => {
                    at = child;
                }
                _ => return Some(at),
            }
        }
        None
    }

    /// The point on the paths to a group: down the child most members are
    /// reached through, while most are.
    fn group_point(&self, paths: &Paths, members: usize) -> Option<u32> {
        let limit = members as u64 * 8 / 10;
        // The first of the largest.
        let most = |nodes: &[u32]| {
            nodes
                .iter()
                .copied()
                .enumerate()
                .max_by_key(|&(at, node)| (paths.through[&node].0, Reverse(at)))
                .map(|(_, node)| node)
        };
        let mut at = most(&paths.roots)?;
        while paths.through[&at].0 > limit && !stop_asked() {
            let Some(child) = paths.below.get(&at).and_then(|nodes| most(nodes)) else {
                return Some(at);
            };
            if paths.through[&child].1 * 10 < paths.through[&at].1 * BIG_DROP_TENTHS {
                return Some(at);
            }
            at = child;
        }
        None
    }

    /// The suspects, largest retained first.
    fn suspects(&self, percent: u32) -> Vec<Suspect> {
        let threshold = u64::from(percent) * self.total / 100;
        let mut suspects = Vec::new();
        let mut groups: HashMap<ClassId, (Vec<u32>, u64)> = HashMap::new();
        for number in self.dominator.children(0).iter().map(|&node| node - 1) {
            let retained = self.retained(number);
            if retained > threshold {
                suspects.push(Suspect {
                    members: vec![number],
                    group: None,
                    retained,
                    point: self.single_point(number),
                });
            } else {
                let group = groups.entry(self.snapshot.class_of(number)).or_default();
                group.0.push(number);
                group.1 += retained;
            }
        }
        groups.retain(|_, group| group.1 > threshold);
        if !groups.is_empty() {
            // One search serves all groups: the tree does not depend on the targets.
            let targets = groups
                .values()
                .flat_map(|group| &group.0)
                .copied()
                .collect();
            let tree = self.search(&targets, true);
            let mut all_edges = None;
            for (class, (mut members, retained)) in groups {
                members.sort_unstable();
                let reached = members.iter().any(|&m| tree.1[m as usize] != NONE);
                let tree = if reached {
                    &tree
                } else {
                    all_edges.get_or_insert_with(|| self.search(&targets, false))
                };
                let paths = self.paths(&members, tree, |m| self.retained(m));
                suspects.push(Suspect {
                    point: self.group_point(&paths, members.len()),
                    members,
                    group: Some(class),
                    retained,
                });
            }
        }
        suspects.sort_by_key(|s| (Reverse(s.retained), s.members[0]));
        suspects
    }

    /// `class X` or `X`.
    pub(super) fn label(&self, number: u32) -> String {
        let kind = if self.is_class_object(number) {
            "class "
        } else {
            ""
        };
        format!("{kind}{}", self.own_name(number))
    }

    /// The drops at and under `start`, `None` being the root of the tree.
    /// Each drop more than halves what is left or loses a percent of the heap,
    /// so this calls itself at most about a hundred times deep.
    fn drops(&self, start: Option<u32>, skip: &Regex, out: &mut Vec<Row>) {
        let limit = DROP_PERCENT * self.total / 100;
        let mut at = start;
        while !stop_asked() {
            let node = at.map_or(0, |number| number + 1);
            let children = self.dominator.children(node);
            let size = at.map_or(self.total, |number| self.retained(number));
            let largest = children.first().map(|&child| child - 1);
            let kept = largest.map_or(0, |child| self.retained(child));
            if size.saturating_sub(kept) > limit {
                let mut below = Vec::new();
                for child in children.iter().map(|&child| child - 1) {
                    if self.retained(child) <= limit {
                        break;
                    }
                    self.drops(Some(child), skip, &mut below);
                }
                // A search from the root never lists where it itself ends.
                match (start, at) {
                    (Some(_), Some(point)) => {
                        out.push(self.drop_row(point, children.len(), below, skip));
                    }
                    _ => out.append(&mut below),
                }
                return;
            }
            match largest {
                Some(child) => at = Some(child),
                None => return,
            }
        }
    }

    /// The first of `point` and its dominators whose name `skip` does not
    /// match: `class X @ 0x1f` or `X @ 0x1f`, whole, as MAT matches it.
    fn owner(&self, point: u32, skip: &Regex) -> Option<u32> {
        let mut at = Some(point);
        while let Some(number) = at {
            let name = format!("{} @ 0x{:x}", self.label(number), self.id(number));
            if !skip.is_match(&name) {
                break;
            }
            at = self
                .dominator
                .immediate_dominator(self.id(number))
                .and_then(|id| self.snapshot.number_of(id));
        }
        at
    }

    fn drop_row(&self, point: u32, children: usize, below: Vec<Row>, skip: &Regex) -> Row {
        let owner = self.owner(point, skip);
        Row {
            cells: vec![
                CellValue::Id(self.id(point)),
                text(self.label(point)),
                int(self.retained(point)),
                int(children as u64),
                owner.map_or(CellValue::Null, |o| CellValue::Id(self.id(o))),
                text(owner.map_or_else(|| "<ROOT>".to_string(), |o| self.label(o))),
                int(owner.map_or(self.total, |o| self.retained(o))),
            ],
            of: RowOf::Node(point, Arc::new(below)),
        }
    }

    fn share(&self, part: u64) -> CellValue {
        CellValue::Share(part, self.total)
    }
}

fn text(value: impl Into<String>) -> CellValue {
    CellValue::Str(value.into())
}

fn int(value: u64) -> CellValue {
    CellValue::Int(value as i64)
}

/// The `find_leaks` table: one row for each suspect.
pub(crate) fn table<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
    percent: u32,
) -> Vec<Row> {
    let heap = Heap::new(snapshot, dominator);
    heap.suspects(percent)
        .into_iter()
        .map(|suspect| {
            let (name, address) = match suspect.group {
                Some(class) => (heap.class_name(class).to_string(), CellValue::Null),
                None => {
                    let number = suspect.members[0];
                    (heap.label(number), CellValue::Id(heap.id(number)))
                }
            };
            let point = suspect.point;
            let kept = point.map(|p| heap.retained(p));
            let what = match suspect.group {
                Some(_) => format!("leak suspect: instances of {name}"),
                None => format!("leak suspect: {}", heap.name(suspect.members[0])),
            };
            Row {
                cells: vec![
                    text(name),
                    address,
                    int(suspect.members.len() as u64),
                    int(suspect.retained),
                    heap.share(suspect.retained),
                    point.map_or(CellValue::Null, |p| CellValue::Id(heap.id(p))),
                    point.map_or_else(|| text("not found"), |p| text(heap.label(p))),
                    kept.map_or(CellValue::Null, int),
                    kept.map_or(CellValue::Null, |k| heap.share(k)),
                ],
                of: RowOf::Section(Arc::new(Section {
                    what,
                    set: ObjectSet::new(suspect.members),
                    rows: Vec::new(),
                })),
            }
        })
        .collect()
}

/// The `big_drops_in_dominator_tree` rows: where a large structure splits into
/// many small parts. A row's rows are the drops found below it.
pub(crate) fn big_drops<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
    skip: &Regex,
) -> Vec<Row> {
    let mut rows = Vec::new();
    Heap::new(snapshot, dominator).drops(None, skip, &mut rows);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::build_dominator_tree;
    use crate::hprof::{GcRoot, GcRootType, HeapObject, ObjectGraph, ObjectKind};

    #[test]
    fn of_equally_near_referrers_the_lowest_address_is_the_parent() {
        let mut graph = ObjectGraph::new(8);
        // The lower root leads to the higher of the two middle objects.
        for (id, references) in [(1, vec![40]), (2, vec![30]), (30, vec![50]), (40, vec![50])] {
            add(&mut graph, id, references);
        }
        add(&mut graph, 50, Vec::new());
        for object_id in [1, 2] {
            graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::StickyClass,
            });
        }
        let dominator = build_dominator_tree(&graph);
        let heap = Heap {
            snapshot: &graph,
            dominator: &dominator,
            ids: graph.object_ids(),
            total: 0,
        };
        let number = |id| Snapshot::number_of(&graph, id).unwrap();

        let (_, parent) = heap.search(&HashSet::from([number(50)]), true);

        assert_eq!(parent[number(50) as usize], number(30));
    }

    #[test]
    fn a_drop_below_a_drop_is_its_row() {
        let mut graph = ObjectGraph::new(8);
        // 1 splits into 2 and 3; 2 splits again into 4 and 5.
        for (id, references) in [(1, vec![2, 3]), (2, vec![4, 5])] {
            add(&mut graph, id, references);
        }
        for id in [3, 4, 5] {
            add(&mut graph, id, Vec::new());
        }
        graph.gc_roots.push(GcRoot {
            object_id: 1,
            root_type: GcRootType::StickyClass,
        });
        let dominator = build_dominator_tree(&graph);

        let rows = big_drops(&graph, &dominator, &Regex::new("^x$").unwrap());

        // The search from the root passes object 1 without listing it, and
        // lists what it finds below: 2, with 4 and 5 under it, and 3.
        let ids = |rows: &[Row]| {
            rows.iter()
                .map(|row| row.cells[0].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&rows), [CellValue::Id(2), CellValue::Id(3)]);
        let below: Vec<_> = rows
            .iter()
            .map(|row| match &row.of {
                RowOf::Node(_, below) => ids(below),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(
            below,
            [vec![CellValue::Id(4), CellValue::Id(5)], Vec::new()]
        );
    }

    fn add(graph: &mut ObjectGraph, id: u64, references: Vec<u64>) {
        graph.objects.insert(
            id,
            HeapObject {
                id,
                class_id: 0,
                shallow_size: 16,
                references,
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
    }
}
