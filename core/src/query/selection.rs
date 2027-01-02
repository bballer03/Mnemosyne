//! `sample_objects` and `select_objects_by_field`: object lists taken from a
//! set. See docs/parity/specs/P4-21-sample-objects.md and
//! docs/parity/specs/P4-22-select-by-field.md.

use std::cmp::Reverse;

use super::overview::NOT_AVAILABLE;
use super::ObjectSet;
use crate::graph::DominatorTree;
use crate::hprof::{FieldValue, ObjectId};
use crate::operation::stop_asked;
use crate::snapshot::Snapshot;

const SAMPLES: &str =
    "FIRST, LAST, RANDOM, LARGEST_RETAINED, LARGEST_SHALLOW, SMALLEST_RETAINED, SMALLEST_SHALLOW";

/// `number` objects of `set`, picked by `sample`. A set no bigger than that
/// comes back whole.
pub(super) fn sample(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: &ObjectSet,
    sample: Option<&str>,
    number: Option<&str>,
) -> Result<Vec<u32>, String> {
    let kind = sample.unwrap_or("RANDOM").to_ascii_uppercase();
    let number = number.map_or(Ok(10_000), |given| {
        given
            .parse()
            .ok()
            .filter(|&n: &usize| n > 0)
            .ok_or_else(|| format!("-number takes a whole number from 1, not '{given}'"))
    })?;
    let mut objects = set.numbers().to_vec();
    if !SAMPLES.split(", ").any(|name| name == kind) {
        return Err(format!("-sample takes one of {SAMPLES}, not '{kind}'"));
    }
    if objects.len() <= number {
        return Ok(objects);
    }
    let ids = snapshot.object_ids().0;
    let shallow = |&n: &u32| snapshot.shallow_size(n);
    let retained = |&n: &u32| dominator.retained_size(ids[n as usize]);
    // The sorts are stable: equal sizes keep object order.
    match kind.as_str() {
        "FIRST" => {}
        "LAST" => return Ok(objects.split_off(objects.len() - number)),
        "LARGEST_SHALLOW" => objects.sort_by_key(|n| Reverse(shallow(n))),
        "SMALLEST_SHALLOW" => objects.sort_by_key(shallow),
        "LARGEST_RETAINED" => objects.sort_by_cached_key(|n| Reverse(retained(n))),
        "SMALLEST_RETAINED" => objects.sort_by_cached_key(retained),
        _ => {
            shuffle_front(&mut objects, number);
            objects.truncate(number);
            objects.sort_unstable();
        }
    }
    objects.truncate(number);
    Ok(objects)
}

/// Move a random choice of `number` objects to the front. The seed is fixed,
/// so that a run can be repeated.
fn shuffle_front(objects: &mut [u32], number: usize) {
    let mut state = 0u64;
    for at in 0..number {
        // SplitMix64.
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^= mixed >> 31;
        let left = (objects.len() - at) as u64;
        objects.swap(at, at + (mixed % left) as usize);
    }
}

/// Where a field path ends for one object.
enum Found {
    Object(u32),
    /// No such field, null, or a primitive at the end.
    Nothing,
    /// A primitive in the middle, or an object the dump does not hold.
    Stopped,
}

/// The distinct objects that `path` (`a.b.c`) leads to from the objects of
/// `set`, and what to say about the paths that could not be followed.
pub(super) fn by_field(
    snapshot: &impl Snapshot,
    set: &ObjectSet,
    path: &str,
) -> Result<(Vec<u32>, Option<String>), String> {
    if !snapshot.values_available() {
        return Err(format!(
            "{NOT_AVAILABLE}: the dump cannot be read, so the fields are unknown"
        ));
    }
    let names: Vec<&str> = path.split('.').collect();
    let ids = snapshot.object_ids().0;
    let (mut found, mut stopped) = (Vec::new(), 0usize);
    for &number in set.numbers().iter().take_while(|_| !stop_asked()) {
        match follow(snapshot, ids[number as usize], &names) {
            Found::Object(to) => found.push(to),
            Found::Nothing => {}
            Found::Stopped => stopped += 1,
        }
    }
    let note = (stopped > 0).then(|| {
        format!(
            "{stopped} objects were left out: {path} runs into a primitive value \
             or an object the dump does not hold"
        )
    });
    Ok((ObjectSet::new(found).numbers().to_vec(), note))
}

fn follow(snapshot: &impl Snapshot, mut id: ObjectId, names: &[&str]) -> Found {
    for (at, &name) in names.iter().enumerate() {
        match field(snapshot, id, name) {
            Some(FieldValue::ObjectRef(Some(to))) => id = to,
            Some(FieldValue::ObjectRef(None)) | None => return Found::Nothing,
            Some(_) if at + 1 == names.len() => return Found::Nothing,
            Some(_) => return Found::Stopped,
        }
        if snapshot.number_of(id).is_none() {
            return Found::Stopped;
        }
    }
    snapshot.number_of(id).map_or(Found::Stopped, Found::Object)
}

/// A class object's fields are its statics; of two fields with one name the
/// most derived class's is read.
fn field(snapshot: &impl Snapshot, id: ObjectId, name: &str) -> Option<FieldValue> {
    if snapshot.class(id).is_some() {
        let statics = snapshot.statics(id);
        return statics
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.clone());
    }
    snapshot.field(snapshot.object(id)?, name)
}
