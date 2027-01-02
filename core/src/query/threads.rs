//! What each thread was doing and what it holds: `thread_overview`,
//! `thread_details` and `thread_stack`.
//! See docs/parity/specs/P4-01-03-threads.md.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::analysis::string_analysis::{char_array_text, extract_string_value};
use crate::graph::DominatorTree;
use crate::hprof::{ClassId, FieldValue, GcRootType, ObjectId, StackFrame};
use crate::operation::until_stopped;
use crate::snapshot::Snapshot;

use super::links;
use super::overview::{subclasses, NOT_AVAILABLE};
use super::registry::{Heading, Row, RowOf};
use super::{CellValue, ObjectSet};

/// The bits of `threadStatus`, in the order they are told.
const STATES: &[(i32, &str)] = &[
    (0x1, "alive"),
    (0x400, "blocked on monitor enter"),
    (0x0040_0000, "in native"),
    (0x100, "in object wait"),
    (0x0020_0000, "interrupted"),
    (0x200, "parked"),
    (0x4, "runnable"),
    (0x40, "sleeping"),
    (0x0010_0000, "suspended"),
    (0x2, "terminated"),
    (0x1000_0000, "vendor 1"),
    (0x2000_0000, "vendor 2"),
    (0x4000_0000, "vendor 3"),
    (0x80, "waiting"),
    (0x10, "waiting indefinitely"),
    (0x20, "waiting with timeout"),
];
const BLOCKED: i32 = 0x400;

/// One thread object and its stack.
struct Thread<'a> {
    number: u32,
    /// The frames, top first, each with the numbers of its locals. `None` if
    /// the dump holds no stack trace for the thread.
    frames: Option<Vec<(&'a StackFrame, Vec<u32>)>>,
}

/// `class @ address`.
fn label(snapshot: &impl Snapshot, number: u32) -> String {
    let id = snapshot.object_ids().0[number as usize];
    let name = match snapshot.class(id) {
        Some(class) => format!("class {}", class.name.as_deref().unwrap_or("<unknown>")),
        None => snapshot
            .class_name(snapshot.class_of(number))
            .unwrap_or("<unknown>")
            .to_string(),
    };
    format!("{name} @ 0x{id:08X}")
}

/// `at Class.method(signature) (File:line)`.
fn frame_line(frame: &StackFrame) -> String {
    // MAT writes nothing for a file the dump does not name, and no space
    // before the mark.
    let file = frame.source_file.as_deref().unwrap_or("");
    let marked = |mark: &str| match file {
        "" => mark.to_string(),
        file => format!("{file}{mark}"),
    };
    let place = match frame.line_number {
        line @ 1.. => format!("{file}:{line}"),
        -2 => marked("(Compiled Code)"),
        -3 => marked("(Native Method)"),
        _ => file.to_string(),
    };
    format!(
        "at {}.{}{} ({place})",
        frame.class_name, frame.method_name, frame.signature
    )
}

/// The thread objects among `set`, or all of the dump's, in address order. An
/// object of a set that is no thread is an error.
fn threads<'a, S: Snapshot>(
    snapshot: &'a S,
    set: Option<&ObjectSet>,
) -> Result<Vec<Thread<'a>>, String> {
    let classes: HashSet<ClassId> = subclasses(snapshot, "java.lang.Thread");
    // The serials of each thread object's root record.
    let mut serials: HashMap<ObjectId, (u32, u32)> = HashMap::new();
    // The objects each thread's frames hold, by thread serial and frame.
    let mut locals: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for root in snapshot.gc_roots() {
        match root.root_type {
            GcRootType::ThreadObject {
                thread_serial,
                stack_trace_serial,
            } => {
                serials
                    .entry(root.object_id)
                    .or_insert((thread_serial, stack_trace_serial));
            }
            GcRootType::JavaFrame {
                thread_serial,
                frame,
            }
            | GcRootType::JniLocal {
                thread_serial,
                frame,
            } => {
                if let Some(number) = snapshot.number_of(root.object_id) {
                    locals
                        .entry((thread_serial, frame))
                        .or_default()
                        .push(number);
                }
            }
            _ => {}
        }
    }
    // A thread object root that is a bare `Object` is a thread too.
    let bare = |number| {
        snapshot.class_name(snapshot.class_of(number)) == Some("java.lang.Object")
            && serials.contains_key(&snapshot.object_ids().0[number as usize])
    };
    let is_thread = |number| classes.contains(&snapshot.class_of(number)) || bare(number);
    let numbers: Vec<u32> = match set {
        Some(set) => {
            if let Some(&other) = set.numbers().iter().find(|&&n| !is_thread(n)) {
                return Err(format!("{} is not a thread", label(snapshot, other)));
            }
            set.numbers().to_vec()
        }
        None => until_stopped(0..snapshot.object_ids().0.len() as u32)
            .filter(|&n| is_thread(n))
            .collect(),
    };
    let any_frames = serials.values().any(|&(_, trace)| {
        let trace = snapshot.stack_trace(trace);
        trace.is_some_and(|trace| !trace.frame_ids.is_empty())
    });
    Ok(numbers
        .into_iter()
        .map(|number| {
            let id = snapshot.object_ids().0[number as usize];
            let frames = serials.get(&id).and_then(|&(thread, trace)| {
                let trace = snapshot.stack_trace(trace)?;
                // In a dump where no thread has a frame (the old hprof agent),
                // an empty trace says nothing: MAT calls it unavailable.
                if trace.frame_ids.is_empty() && !any_frames {
                    return None;
                }
                let frames = trace.frame_ids.iter().enumerate();
                Some(
                    frames
                        .filter_map(|(at, &frame)| {
                            let frame = snapshot.stack_frame(frame)?;
                            let mut held = locals
                                .get(&(thread, at as u32))
                                .cloned()
                                .unwrap_or_default();
                            // One object can have several root records.
                            let mut seen = HashSet::new();
                            held.retain(|&n| seen.insert(n));
                            Some((frame, held))
                        })
                        .collect(),
                )
            });
            Thread { number, frames }
        })
        .collect())
}

/// The field `name` of an object, or else of its `holder`, where Java 19 moved
/// a thread's settings.
fn setting(snapshot: &impl Snapshot, id: ObjectId, name: &str) -> Option<FieldValue> {
    let field = |id, name| snapshot.field(snapshot.object(id)?, name);
    field(id, name).or_else(|| match field(id, "holder")? {
        FieldValue::ObjectRef(Some(holder)) => field(holder, name),
        _ => None,
    })
}

/// A thread's name and settings, as its row shows them.
struct About {
    name: CellValue,
    context_class_loader: CellValue,
    daemon: CellValue,
    priority: CellValue,
    state: CellValue,
    state_value: CellValue,
    blocked: bool,
}

fn about(snapshot: &impl Snapshot, number: u32) -> About {
    let id = snapshot.object_ids().0[number as usize];
    if !snapshot.values_available() {
        let missing = || CellValue::Str(NOT_AVAILABLE.to_string());
        return About {
            name: missing(),
            context_class_loader: missing(),
            daemon: missing(),
            priority: CellValue::Null,
            state: missing(),
            state_value: missing(),
            blocked: false,
        };
    }
    let reference = |name| match setting(snapshot, id, name) {
        Some(FieldValue::ObjectRef(Some(to))) => Some(to),
        _ => None,
    };
    let name = thread_name(snapshot, number);
    let status = match setting(snapshot, id, "threadStatus") {
        Some(FieldValue::Int(status)) => Some(status),
        _ => None,
    };
    let daemon = match setting(snapshot, id, "daemon").or_else(|| setting(snapshot, id, "isDaemon"))
    {
        Some(FieldValue::Boolean(daemon)) => CellValue::Str(daemon.to_string()),
        _ => CellValue::Null,
    };
    let text = |value: Option<String>| value.map_or(CellValue::Null, CellValue::Str);
    About {
        name: text(name),
        context_class_loader: text(
            reference("contextClassLoader")
                .and_then(|to| snapshot.number_of(to))
                .map(|to| label(snapshot, to)),
        ),
        daemon,
        priority: match setting(snapshot, id, "priority") {
            Some(FieldValue::Int(priority)) => CellValue::Int(priority.into()),
            _ => CellValue::Null,
        },
        state: text(status.map(|status| {
            let set: Vec<&str> = STATES
                .iter()
                .filter(|(bit, _)| status & bit != 0)
                .map(|&(_, name)| name)
                .collect();
            format!("[{}]", set.join(", "))
        })),
        state_value: text(status.map(|status| format!("0x{status:x}"))),
        blocked: status.is_some_and(|status| status & BLOCKED != 0),
    }
}

/// The name of a thread object.
pub(super) fn thread_name(snapshot: &impl Snapshot, number: u32) -> Option<String> {
    let id = snapshot.object_ids().0[number as usize];
    let to = match setting(snapshot, id, "name")? {
        FieldValue::ObjectRef(Some(to)) => to,
        _ => return None,
    };
    // Up to Java 6 the name is a `char[]`, not a String.
    extract_string_value(snapshot, to).or_else(|| char_array_text(snapshot, to))
}

/// For each of these thread objects, what its frames hold, each once.
pub(super) fn locals(snapshot: &impl Snapshot, numbers: &[u32]) -> Vec<(u32, Vec<u32>)> {
    let set = ObjectSet::new(numbers.to_vec());
    let found = threads(snapshot, Some(&set)).unwrap_or_default();
    let found = found.into_iter().map(|thread| {
        let mut seen = HashSet::new();
        let frames = thread.frames.unwrap_or_default();
        let held = frames.into_iter().flat_map(|(_, held)| held);
        (thread.number, held.filter(|&n| seen.insert(n)).collect())
    });
    found.collect()
}

/// A row of the overview's tree with only its first cell.
fn cells(what: String) -> Vec<CellValue> {
    let mut cells = vec![CellValue::Null; 10];
    cells[0] = CellValue::Str(what);
    cells
}

/// The row of an object a frame holds, or of one such an object references.
pub(super) fn object_row(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    number: u32,
    mark: Option<&str>,
) -> Row {
    let mut cells = cells(label(snapshot, number));
    if let Some(mark) = mark {
        cells[1] = CellValue::Str(mark.to_string());
    }
    cells[2] = CellValue::Int(snapshot.shallow_size(number) as i64);
    cells[3] = CellValue::Int(dominator.retained_sizes_by_number()[number as usize] as i64);
    Row::new(cells, RowOf::Local(number))
}

/// The rows under a local: what it references.
pub(super) fn referenced_rows(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    number: u32,
) -> Vec<Row> {
    links::referenced(snapshot, number, false)
        .into_iter()
        .map(|to| object_row(snapshot, dominator, to, None))
        .collect()
}

/// The largest retained size among a frame's locals.
fn largest_local(dominator: &DominatorTree, locals: &[u32]) -> Option<u64> {
    let retained = dominator.retained_sizes_by_number();
    locals.iter().map(|&n| retained[n as usize]).max()
}

/// The thread's row, with no rows under it yet.
fn thread_row(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    number: u32,
    about: About,
) -> Vec<CellValue> {
    let mut cells = cells(label(snapshot, number));
    cells[1] = about.name;
    cells[2] = CellValue::Int(snapshot.shallow_size(number) as i64);
    cells[3] = CellValue::Int(dominator.retained_sizes_by_number()[number as usize] as i64);
    cells[5] = about.context_class_loader;
    cells[6] = about.daemon;
    cells[7] = about.priority;
    cells[8] = about.state;
    cells[9] = about.state_value;
    cells
}

/// One row per thread, largest retained first, over its frames and their locals.
pub(super) fn thread_overview(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: Option<&ObjectSet>,
) -> Result<Vec<Row>, String> {
    let monitors: HashSet<ObjectId> = snapshot
        .gc_roots()
        .iter()
        .filter(|root| matches!(root.root_type, GcRootType::MonitorUsed))
        .map(|root| root.object_id)
        .collect();
    let mut found = threads(snapshot, set)?;
    let retained = dominator.retained_sizes_by_number();
    found.sort_by_key(|t| (std::cmp::Reverse(retained[t.number as usize]), t.number));
    let rows = found.into_iter().map(|thread| {
        let about = about(snapshot, thread.number);
        let frames = thread.frames.unwrap_or_default();
        let top = frames.iter().position(|(f, _)| f.line_number != -3);
        let below: Vec<Row> = frames
            .iter()
            .enumerate()
            .map(|(at, (frame, locals))| {
                let held = locals.iter().map(|&number| {
                    let id = snapshot.object_ids().0[number as usize];
                    let mark = match monitors.contains(&id) {
                        // Where a blocked thread waits to get in.
                        true if about.blocked && top == Some(at) => "<local>, blocked on",
                        true => "<local>, busy monitor",
                        false => "<local>",
                    };
                    object_row(snapshot, dominator, number, Some(mark))
                });
                let mut cells = cells(frame_line(frame));
                if let Some(largest) = largest_local(dominator, locals) {
                    cells[4] = CellValue::Int(largest as i64);
                }
                Row::new(
                    cells,
                    RowOf::Heading(Heading::Rows(Arc::new(held.collect()))),
                )
            })
            .collect();
        let cells = thread_row(snapshot, dominator, thread.number, about);
        Row::new(cells, RowOf::Node(thread.number, Arc::new(below)))
    });
    Ok(rows.collect())
}

/// For each thread, what its overview row says as name and value, then its stack.
pub(super) fn thread_details(
    snapshot: &impl Snapshot,
    dominator: &DominatorTree,
    set: &ObjectSet,
    names: &[&str],
) -> Result<Vec<Row>, String> {
    let mut rows = Vec::new();
    for thread in threads(snapshot, Some(set))? {
        let about = about(snapshot, thread.number);
        let cells = thread_row(snapshot, dominator, thread.number, about);
        let of = || RowOf::Value(Some(thread.number));
        for (&name, value) in names.iter().zip(cells) {
            rows.push(Row::new(
                vec![CellValue::Str(name.to_string()), value],
                of(),
            ));
        }
        for (frame, _) in thread.frames.iter().flatten() {
            let cells = vec![
                CellValue::Str("stack".to_string()),
                CellValue::Str(frame_line(frame)),
            ];
            rows.push(Row::new(cells, of()));
        }
    }
    Ok(rows)
}

/// Each thread's name, then its frames, one line each.
pub(super) fn thread_stack(snapshot: &impl Snapshot, set: &ObjectSet) -> Result<Vec<Row>, String> {
    let found = threads(snapshot, Some(set))?;
    if found.iter().all(|thread| thread.frames.is_none()) {
        return Err(format!(
            "thread stacks are {NOT_AVAILABLE}: the dump holds none for these threads"
        ));
    }
    let mut rows = Vec::new();
    for thread in found {
        let name = match about(snapshot, thread.number).name {
            CellValue::Str(name) => name,
            _ => String::new(),
        };
        let mut line = |text: String| {
            let cells = vec![CellValue::Str(text)];
            rows.push(Row::new(cells, RowOf::Value(Some(thread.number))));
        };
        line(format!("{} : {name}", label(snapshot, thread.number)));
        match &thread.frames {
            Some(frames) => frames
                .iter()
                .for_each(|(frame, _)| line(format!("  {}", frame_line(frame)))),
            None => line(format!("  {NOT_AVAILABLE}")),
        }
    }
    Ok(rows)
}
