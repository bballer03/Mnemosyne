//! Retained size of a group of objects.
//!
//! A group retains what would become unreachable if all its members were
//! removed. That is not the sum of the members' retained sizes: members nest
//! inside one another (a linked list), and two members can keep alive an object
//! that neither of them retains alone.

use std::collections::{HashMap, VecDeque};

use crate::operation::stop_asked;
use crate::snapshot::{Object, Snapshot};

/// The group, or set, of an object that has none. Four bytes each: a heap has
/// tens of millions of objects.
const NONE: u32 = u32::MAX;

/// Retained size of each of `group_count` disjoint groups. `group_of` names the
/// group (`0..group_count`) of an object, or `None` if it is in no group.
///
/// All groups are answered by one walk. Each reachable object gets the set of
/// groups that every path from the roots passes through (its own included);
/// the object is in the retained set of exactly those groups.
pub fn group_retained_sizes(
    graph: &impl Snapshot,
    group_count: usize,
    group_of: impl Fn(Object<'_>) -> Option<usize>,
) -> Vec<u64> {
    let groups = graph.objects().map(group_of);
    retained_by_number(graph, group_count, groups)
}

/// [`group_retained_sizes`] for a caller that knows each object's group without
/// building the object: `groups` gives them in object number order.
pub(crate) fn retained_by_number(
    graph: &impl Snapshot,
    group_count: usize,
    groups: impl Iterator<Item = Option<usize>>,
) -> Vec<u64> {
    if stop_asked() {
        return vec![0; group_count];
    }
    // By object number. An object is in no group or in one.
    let groups: Vec<u32> = groups
        .map(|group| group.map_or(NONE, |group| group as u32))
        .collect();
    let group = |number: u32| {
        Some(groups[number as usize])
            .filter(|&group| group != NONE)
            .map(|group| group as usize)
    };
    // Sets are shared: most objects have one of a few.
    let mut sets = SetPool::default();
    // The index of each object's set. Sets only shrink, so the walk ends.
    let mut set_of = vec![NONE; groups.len()];
    let mut queue: VecDeque<u32> = VecDeque::new();

    for number in graph.root_object_ids().filter_map(|id| graph.number_of(id)) {
        set_of[number as usize] = sets.intern(group(number).into_iter().collect()) as u32;
        queue.push_back(number);
    }

    while let Some(number) = queue.pop_front() {
        if stop_asked() {
            break;
        }
        let from = set_of[number as usize] as usize;
        for next in graph.outgoing_numbers(number) {
            let through = sets.with(from, group(next));
            let old = set_of[next as usize];
            let new = if old == NONE {
                through
            } else {
                sets.intersection(old as usize, through)
            };
            let new = new as u32;
            if old != new {
                set_of[next as usize] = new;
                queue.push_back(next);
            }
        }
    }

    let mut retained = vec![0; group_count];
    for (number, &set) in set_of.iter().enumerate() {
        if set != NONE {
            let size = graph.shallow_size(number as u32);
            for &group in &sets.sets[set as usize] {
                retained[group] += size;
            }
        }
    }
    retained
}

/// The retained set of `members` (object numbers, ascending): the members and
/// everything no root reaches once they are removed. Ascending.
pub(crate) fn retained_set(graph: &impl Snapshot, members: &[u32]) -> Vec<u32> {
    if members.is_empty() {
        return Vec::new();
    }
    let count = graph.object_ids().0.len();
    // Members are never entered, so they count as not reached.
    let mut member = vec![false; count];
    for &number in members {
        member[number as usize] = true;
    }
    let mut reached = vec![false; count];
    let mut stack: Vec<u32> = Vec::new();
    let mut visit = |number: u32, stack: &mut Vec<u32>| {
        let at = number as usize;
        if !member[at] && !reached[at] {
            reached[at] = true;
            stack.push(number);
        }
    };
    for number in graph.root_object_ids().filter_map(|id| graph.number_of(id)) {
        visit(number, &mut stack);
    }
    while let Some(number) = stack.pop() {
        if stop_asked() {
            break;
        }
        for next in graph.outgoing_numbers(number) {
            visit(next, &mut stack);
        }
    }
    (0..count as u32)
        .filter(|&number| !reached[number as usize])
        .collect()
}

/// Distinct sorted sets of group numbers, with the operations on them cached.
#[derive(Default)]
struct SetPool {
    sets: Vec<Vec<usize>>,
    index: HashMap<Vec<usize>, usize>,
    added: HashMap<(usize, usize), usize>,
    intersected: HashMap<(usize, usize), usize>,
}

impl SetPool {
    fn intern(&mut self, set: Vec<usize>) -> usize {
        if let Some(&index) = self.index.get(&set) {
            return index;
        }
        self.sets.push(set.clone());
        self.index.insert(set, self.sets.len() - 1);
        self.sets.len() - 1
    }

    fn with(&mut self, set: usize, group: Option<usize>) -> usize {
        let Some(group) = group else { return set };
        if let Some(&result) = self.added.get(&(set, group)) {
            return result;
        }
        let mut members = self.sets[set].clone();
        if let Err(position) = members.binary_search(&group) {
            members.insert(position, group);
        }
        let result = self.intern(members);
        self.added.insert((set, group), result);
        result
    }

    fn intersection(&mut self, a: usize, b: usize) -> usize {
        if a == b {
            return a;
        }
        let key = (a.min(b), a.max(b));
        if let Some(&result) = self.intersected.get(&key) {
            return result;
        }
        let members = self.sets[a]
            .iter()
            .filter(|group| self.sets[b].binary_search(group).is_ok())
            .copied()
            .collect();
        let result = self.intern(members);
        self.intersected.insert(key, result);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hprof::{GcRoot, GcRootType, HeapObject, ObjectKind};
    use crate::hprof::{ObjectGraph, ObjectId};

    /// Objects as (id, class, references), each 10 bytes, root object 1.
    fn graph(objects: &[(ObjectId, u64, &[ObjectId])]) -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        for &(id, class_id, references) in objects {
            graph.objects.insert(
                id,
                HeapObject {
                    id,
                    class_id,
                    shallow_size: 10,
                    references: references.to_vec(),
                    field_data: Vec::new(),
                    kind: ObjectKind::Instance,
                },
            );
        }
        graph.gc_roots.push(GcRoot {
            object_id: 1,
            root_type: GcRootType::StickyClass,
        });
        graph
    }

    fn by_class(graph: &ObjectGraph) -> Vec<u64> {
        group_retained_sizes(graph, 3, |object| Some(object.class_id() as usize - 100))
    }

    #[test]
    fn nested_members_are_counted_once() {
        // A list of three nodes (class 101), the last holding a value.
        let graph = graph(&[
            (1, 100, &[2]),
            (2, 101, &[3]),
            (3, 101, &[4]),
            (4, 101, &[5]),
            (5, 102, &[]),
        ]);
        assert_eq!(by_class(&graph), [50, 40, 10]);
    }

    #[test]
    fn object_shared_by_two_members_is_retained_by_the_group() {
        // Both objects of class 101 point to 4; neither dominates it.
        let graph = graph(&[
            (1, 100, &[2, 3]),
            (2, 101, &[4]),
            (3, 101, &[4]),
            (4, 102, &[]),
        ]);
        assert_eq!(by_class(&graph), [40, 30, 10]);
    }

    #[test]
    fn retained_set_holds_what_members_keep_alive_only_together() {
        // 4 is shared by 2 and 3; 5 is also held by the root.
        let graph = graph(&[
            (1, 100, &[2, 3, 5]),
            (2, 101, &[4]),
            (3, 101, &[4, 5]),
            (4, 102, &[]),
            (5, 102, &[]),
        ]);
        // Numbers are the places in address order, one below the ids here.
        assert_eq!(retained_set(&graph, &[1, 2]), [1, 2, 3]);
        assert_eq!(retained_set(&graph, &[1]), [1]);
        assert!(retained_set(&graph, &[]).is_empty());
    }

    #[test]
    fn object_with_a_path_around_the_group_is_not_retained() {
        // 3 is reached through 2 (first) and directly; 9 is unreachable.
        let graph = graph(&[
            (1, 100, &[2, 4]),
            (2, 101, &[3]),
            (3, 102, &[2]),
            (4, 100, &[5]),
            (5, 100, &[3]),
            (9, 101, &[]),
        ]);
        assert_eq!(by_class(&graph), [50, 10, 10]);
    }
}
