//! Why an object is still alive: the shortest paths from it back to GC roots.
//!
//! See docs/parity/specs/P2-17-18-paths.md.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use regex::Regex;

use super::links;
use crate::operation::stop_asked;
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
}

impl PathsFound {
    /// What is said with the result.
    pub fn note(&self) -> String {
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
            links::each_reference(
                snapshot,
                referrer,
                wanted,
                links::ARRAY_PLACES,
                locals,
                |to, field| {
                    if to == target_id {
                        named |= fields.contains(field);
                        other |= !fields.contains(field);
                    }
                },
            );
            named && !other
        }
    }
}
