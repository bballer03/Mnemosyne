//! Why an object is still alive: the shortest paths from it back to GC roots.
//!
//! See docs/parity/specs/P2-17-18-paths.md, and P2-19-merged-paths.md for the
//! paths of a whole set, merged.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use regex::Regex;

use super::leaks::Heap;
use super::links;
use crate::graph::DominatorTree;
use crate::operation::{stop_asked, OperationPhase, Progress};
use crate::snapshot::Snapshot;

/// The references left out unless `-excludes` says otherwise: those that do not
/// keep their target alive.
pub(super) const DEFAULT_EXCLUDES: &str = "java.lang.ref.WeakReference:referent \
    java.lang.ref.SoftReference:referent java.lang.ref.PhantomReference:referent \
    java.lang.ref.Finalizer:unfinalized java.lang.Runtime:<Unfinalized>";

/// One `class[:field,field]` of `-excludes`.
pub(super) struct Exclude {
    pub class: Regex,
    /// `None` leaves out every reference the class's instances hold.
    pub fields: Option<Vec<String>>,
}

/// The paths found, joined where they start the same way.
#[derive(Debug)]
pub(super) struct PathTree {
    /// The object asked about is the first.
    pub nodes: Vec<PathNode>,
    pub found: PathsFound,
}

#[derive(Debug)]
pub(super) struct PathNode {
    pub number: u32,
    /// The objects that come next on the way to a root, as places in `nodes`,
    /// in the order their paths were found.
    pub next: Vec<usize>,
}

/// How many paths a result holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct PathsFound {
    pub count: usize,
    /// Whether there is at least one path more.
    pub more: bool,
    /// Whether any reference was left out of the search.
    pub excluding: bool,
    /// For the merged paths of a set, how many objects it has; `count` of them
    /// have a path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<usize>,
}

impl PathsFound {
    /// What is said with the result.
    pub fn note(&self) -> String {
        if let Some(of) = self.of {
            let count = self.count;
            return format!("{count} of {of} objects have a path");
        }
        match (self.count, self.more) {
            (0, _) if self.excluding => "no path with these exclusions".to_string(),
            (0, _) => "no path to a GC root".to_string(),
            (count, false) => format!("{count} path{} found, no more", plural(count)),
            (count, true) => format!("{count} path{} found, more exist", plural(count)),
        }
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// At most `wanted` paths from `target` to a root, shortest first, without the
/// references of `excluded`: for each class id the fields left out, or all.
pub(super) fn search(
    snapshot: &impl Snapshot,
    target: u32,
    excluded: &HashMap<u64, Option<HashSet<&str>>>,
    wanted: usize,
) -> Arc<PathTree> {
    let ids = snapshot.object_ids().0;
    let mut root = vec![false; ids.len()];
    for record in snapshot.root_records() {
        if let Some(number) = snapshot.number_of(record.object_id) {
            root[number as usize] = true;
        }
    }
    let locals = links::thread_locals(snapshot);
    // One path more than wanted says whether there are more.
    let enough = wanted.saturating_add(1);
    let mut paths: Vec<Vec<u32>> = Vec::new();
    // Each object reached, and the place of the one it was reached from.
    let mut reached: Vec<(u32, usize)> = vec![(target, 0)];
    let mut queue = VecDeque::new();
    let mut seen = vec![false; ids.len()];
    seen[target as usize] = true;
    if root[target as usize] {
        paths.push(vec![target]);
    } else {
        queue.push_back(0);
    }

    while let Some(at) = queue.pop_front() {
        if paths.len() >= enough || stop_asked() {
            break;
        }
        let number = reached[at].0;
        let mut referrers: Vec<u32> = snapshot.incoming_numbers(number).collect();
        // Where the object is a class, its instances come before the other
        // referrers, as in MAT; then the order of the dump's addresses.
        referrers.sort_unstable_by_key(|&referrer| {
            (
                snapshot.class_of(referrer) != ids[number as usize],
                referrer,
            )
        });
        if !excluded.is_empty() {
            referrers.retain(|&referrer| !skips(snapshot, referrer, number, excluded, &locals));
        }
        for &referrer in &referrers {
            if root[referrer as usize] && referrer != number && paths.len() < enough {
                let mut path = vec![referrer];
                let mut back = at;
                loop {
                    path.push(reached[back].0);
                    if back == 0 {
                        break;
                    }
                    back = reached[back].1;
                }
                path.reverse();
                paths.push(path);
            }
        }
        for &referrer in &referrers {
            if !root[referrer as usize] && !seen[referrer as usize] {
                seen[referrer as usize] = true;
                queue.push_back(reached.len());
                reached.push((referrer, at));
            }
        }
    }

    let more = paths.len() > wanted;
    paths.truncate(wanted);
    let found = PathsFound {
        count: paths.len(),
        more,
        excluding: !excluded.is_empty(),
        of: None,
    };
    let mut nodes = vec![PathNode {
        number: target,
        next: Vec::new(),
    }];
    for path in paths {
        let mut at = 0;
        for &number in &path[1..] {
            let known = nodes[at]
                .next
                .iter()
                .copied()
                .find(|&next| nodes[next].number == number);
            at = match known {
                Some(next) => next,
                None => {
                    let next = nodes.len();
                    nodes.push(PathNode {
                        number,
                        next: Vec::new(),
                    });
                    nodes[at].next.push(next);
                    next
                }
            };
        }
    }
    Arc::new(PathTree { nodes, found })
}

/// Whether every reference from `referrer` to `target` is left out.
fn skips(
    snapshot: &impl Snapshot,
    referrer: u32,
    target: u32,
    excluded: &HashMap<u64, Option<HashSet<&str>>>,
    locals: &links::ThreadLocals,
) -> bool {
    let id = snapshot.object_ids().0[referrer as usize];
    // A class object holds the static fields of the class it is.
    let class = match snapshot.class(id) {
        Some(_) => id,
        None => snapshot.class_of(referrer),
    };
    match excluded.get(&class) {
        None => false,
        Some(None) => true,
        Some(Some(fields)) => {
            let target_id = snapshot.object_ids().0[target as usize];
            let (mut named, mut other) = (false, false);
            let wanted = |id| id == target_id;
            links::each_reference(snapshot, referrer, wanted, locals, |to, field| {
                if to == target_id {
                    named |= fields.contains(field);
                    other |= !fields.contains(field);
                }
            });
            named && !other
        }
    }
}

/// No parent: the object was not reached.
const NONE: u32 = u32::MAX;

/// How the rows of merged paths are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Grouping {
    /// A row for each object, roots at the top.
    Roots,
    /// A row for each class, roots at the top.
    RootsByClass,
    /// A row for each class, the set's objects at the top.
    ObjectsByClass,
}

/// One shortest path from a GC root to each object of a set, joined into a
/// tree: every object on them has one object above it.
#[derive(Debug)]
pub(super) struct Shortest {
    /// The object above each; a root's is itself.
    parent: Vec<u32>,
    /// For each object, how many of the set are reached through it, and their
    /// shallow size.
    count: Vec<u32>,
    bytes: Vec<u64>,
    member: Vec<bool>,
    /// The objects under object `n` that lead to some of the set are
    /// `children[first[n]..first[n + 1]]`.
    first: Vec<u32>,
    children: Vec<u32>,
    roots: Vec<u32>,
    /// The objects of the set that have a path, and those of the set.
    pub reached: usize,
    pub of: usize,
    pub excluding: bool,
}

impl Shortest {
    pub(super) fn parent(&self, number: u32) -> Option<u32> {
        Some(self.parent[number as usize]).filter(|&above| above != number && above != NONE)
    }

    pub(super) fn children(&self, number: u32) -> &[u32] {
        let at = number as usize;
        &self.children[self.first[at] as usize..self.first[at + 1] as usize]
    }

    pub(super) fn roots(&self) -> &[u32] {
        &self.roots
    }

    /// How many of the set are reached through `number`, and their shallow size.
    pub(super) fn through(&self, number: u32) -> (u32, u64) {
        (self.count[number as usize], self.bytes[number as usize])
    }

    pub(super) fn is_member(&self, number: u32) -> bool {
        self.member[number as usize]
    }
}

/// The merged paths searched last, so that another grouping of the same set does
/// not search again. It holds for one heap: drop it with that heap.
#[derive(Default)]
pub struct KeptPaths(Mutex<Option<Kept>>);

struct Kept {
    /// What the search was for: its set, and the exclusions as given.
    members: Vec<u32>,
    excludes: String,
    tree: Arc<Shortest>,
}

impl KeptPaths {
    /// The paths kept for this set and these exclusions, else those of `search`.
    /// A search that was told to stop is only part of one, and is not kept.
    pub(super) fn get_or_search(
        &self,
        members: &[u32],
        excludes: &str,
        search: impl FnOnce() -> Arc<Shortest>,
    ) -> Arc<Shortest> {
        if let Ok(kept) = self.0.lock() {
            if let Some(kept) = &*kept {
                if kept.excludes == excludes && kept.members == members {
                    return Arc::clone(&kept.tree);
                }
            }
        }
        // The last one is let go first: two are never held for the slot.
        self.clear();
        let tree = search();
        if let (false, Ok(mut kept)) = (stop_asked(), self.0.lock()) {
            *kept = Some(Kept {
                members: members.to_vec(),
                excludes: excludes.to_string(),
                tree: Arc::clone(&tree),
            });
        }
        tree
    }

    pub fn clear(&self) {
        if let Ok(mut kept) = self.0.lock() {
            *kept = None;
        }
    }
}

/// The paths to `members`, without the references of `excluded`.
pub(super) fn merge<S: Snapshot>(
    snapshot: &S,
    dominator: &DominatorTree,
    members: &[u32],
    excluded: &HashMap<u64, Option<HashSet<&str>>>,
) -> Arc<Shortest> {
    let locals = links::thread_locals(snapshot);
    let ids = snapshot.object_ids().0;
    // The targets left out of the references of the object asked about last.
    let mut left_out: (u32, Option<HashSet<u64>>) = (NONE, None);
    let targets: HashSet<u32> = members.iter().copied().collect();
    let skip = |from, to: u32| {
        if excluded.is_empty() {
            return false;
        }
        if left_out.0 != from {
            left_out = (from, skipped_of(snapshot, from, excluded, &locals));
        }
        left_out
            .1
            .as_ref()
            .is_none_or(|skipped| skipped.contains(&ids[to as usize]))
    };
    // The search ends when the set is found, often well before the last object.
    let mut progress = Progress::new(OperationPhase::Analyzing, "objects", ids.len());
    let (order, parent) =
        Heap::new(snapshot, dominator).search_without(&targets, skip, || progress.step());
    progress.finish();

    let len = ids.len();
    let mut member = vec![false; len];
    let mut count = vec![0u32; len];
    let mut bytes = vec![0u64; len];
    // How many children each object has, then where they start.
    let mut first = vec![0u32; len + 1];
    let mut roots = Vec::new();
    let mut reached = 0;
    // Children come after their parents, so backwards every sum is whole.
    for &number in order.iter().rev() {
        let at = number as usize;
        if targets.contains(&number) {
            member[at] = true;
            count[at] += 1;
            bytes[at] += snapshot.shallow_size(number);
            reached += 1;
        }
        if count[at] == 0 {
            continue;
        }
        let above = parent[at] as usize;
        if above == at {
            roots.push(number);
        } else {
            first[above] += 1;
            count[above] += count[at];
            bytes[above] += bytes[at];
        }
    }
    let mut end = 0;
    for slot in &mut first {
        end += *slot;
        *slot = end;
    }
    let mut children = vec![0; end as usize];
    // Backwards again, each child goes before those already placed.
    for &number in order.iter().rev() {
        let at = number as usize;
        let above = parent[at];
        if count[at] > 0 && above != number {
            first[above as usize] -= 1;
            children[first[above as usize] as usize] = number;
        }
    }
    Arc::new(Shortest {
        parent,
        count,
        bytes,
        member,
        first,
        children,
        roots,
        reached,
        of: targets.len(),
        excluding: !excluded.is_empty(),
    })
}

/// The objects `from` references only in ways that are left out; `None` if all
/// of its references are.
fn skipped_of(
    snapshot: &impl Snapshot,
    from: u32,
    excluded: &HashMap<u64, Option<HashSet<&str>>>,
    locals: &links::ThreadLocals,
) -> Option<HashSet<u64>> {
    let id = snapshot.object_ids().0[from as usize];
    // A class object holds the static fields of the class it is.
    let class = match snapshot.class(id) {
        Some(_) => id,
        None => snapshot.class_of(from),
    };
    match excluded.get(&class) {
        None => Some(HashSet::new()),
        Some(fields) => skipped_by(snapshot, from, fields, locals),
    }
}

/// [`skipped_of`] for an object whose left out `fields` are known.
fn skipped_by(
    snapshot: &impl Snapshot,
    from: u32,
    fields: &Option<HashSet<&str>>,
    locals: &links::ThreadLocals,
) -> Option<HashSet<u64>> {
    match fields {
        None => None,
        Some(fields) => {
            let (mut named, mut other) = (HashSet::new(), HashSet::new());
            links::each_reference(
                snapshot,
                from,
                |_| true,
                locals,
                |to, field| {
                    if fields.contains(field) {
                        named.insert(to);
                    } else {
                        other.insert(to);
                    }
                },
            );
            named.retain(|to| !other.contains(to));
            Some(named)
        }
    }
}

/// The fields left out of one object; `None` leaves out all.
type Fields<'a> = Option<HashSet<&'a str>>;

/// Which objects the walk from `start` enters, never entering those of
/// `stops`. `left_out` says which references of an object are not followed.
fn reached<'a>(
    snapshot: &impl Snapshot,
    start: impl Iterator<Item = u32>,
    stops: &[bool],
    left_out: impl Fn(u32) -> Option<&'a Fields<'a>>,
) -> Vec<bool> {
    let locals = links::thread_locals(snapshot);
    let ids = snapshot.object_ids().0;
    let mut reached = vec![false; ids.len()];
    let mut stack = Vec::new();
    let mut visit = |number: u32, stack: &mut Vec<u32>| {
        let at = number as usize;
        if !stops.get(at).copied().unwrap_or(false) && !reached[at] {
            reached[at] = true;
            stack.push(number);
        }
    };
    for number in start {
        visit(number, &mut stack);
    }
    while let Some(number) = stack.pop() {
        if stop_asked() {
            break;
        }
        let skipped = match left_out(number) {
            None => HashSet::new(),
            Some(fields) => match skipped_by(snapshot, number, fields, &locals) {
                Some(skipped) => skipped,
                None => continue,
            },
        };
        for next in snapshot.outgoing_numbers(number) {
            if skipped.is_empty() || !skipped.contains(&ids[next as usize]) {
                visit(next, &mut stack);
            }
        }
    }
    reached
}

fn roots<S: Snapshot>(snapshot: &S) -> impl Iterator<Item = u32> + '_ {
    let roots = snapshot.root_object_ids();
    roots.filter_map(|id| snapshot.number_of(id))
}

fn marked(count: usize, members: &[u32]) -> Vec<bool> {
    let mut marked = vec![false; count];
    for &number in members {
        marked[number as usize] = true;
    }
    marked
}

/// What would go if `members` stayed but their `fields` were cleared.
pub(super) fn retained_through<S: Snapshot>(
    snapshot: &S,
    members: &[u32],
    fields: HashSet<&str>,
) -> Vec<u32> {
    let count = snapshot.object_ids().0.len();
    let member = marked(count, members);
    let fields = Some(fields);
    let kept = reached(snapshot, roots(snapshot), &[], |number| {
        member[number as usize].then_some(&fields)
    });
    (0..count as u32)
        .filter(|&number| !kept[number as usize])
        .collect()
}

/// What `members` reach that no root reaches without passing them, when the
/// references of `classes` instances and of `objects` that are named do not
/// count on the way from the roots.
pub(super) fn retained_without<S: Snapshot>(
    snapshot: &S,
    members: &[u32],
    classes: &HashMap<u64, Fields>,
    objects: &HashMap<u32, Fields>,
) -> Vec<u32> {
    let count = snapshot.object_ids().0.len();
    let kept = reached(
        snapshot,
        roots(snapshot),
        &marked(count, members),
        |number| {
            objects
                .get(&number)
                .or_else(|| classes.get(&snapshot.class_of(number)))
        },
    );
    // This walk does not go through what the roots keep: a class kept only
    // through an excluded reference is not entered by way of another.
    let held = reached(snapshot, members.iter().copied(), &kept, |_| None);
    (0..count as u32)
        .filter(|&number| held[number as usize])
        .collect()
}
