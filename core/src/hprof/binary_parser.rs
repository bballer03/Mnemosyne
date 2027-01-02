//! Binary HPROF parser that produces an [`ObjectGraph`].
//!
//! This module reads HPROF heap-dump files (format version 1.0.x)
//! and populates the `object_graph` types directly.

use super::gzip::DumpReader;
use super::heaps::{self, HeapCounter};
use super::object_graph::{
    field_types, field_value_size, read_field_value, ClassId, ClassInfo, FieldDescriptor,
    FieldValue, GcRoot, GcRootType, LoadedClass, ObjectGraph, ObjectId, ObjectKind, StackFrame,
    StackTrace,
};
use super::tags::*;
use super::values::{self, Values};
use crate::errors::{CoreError, CoreResult};
use crate::graph::metrics::handle_unreachable;
use crate::hprof::{decode_name, java_class_name};
use crate::operation;
use crate::operation::{
    NoopOperationObserver, OperationObserver, OperationPhase, OperationProgressSnapshot,
};
use byteorder::{BigEndian, ReadBytesExt};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const CANCELLATION_CHECK_INTERVAL: usize = 1024;

fn ensure_not_cancelled(observer: &dyn OperationObserver) -> CoreResult<()> {
    if observer.is_cancelled() {
        Err(CoreError::OperationCancelled)
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    /// Keep the objects no GC root leads to, instead of removing them.
    pub keep_unreachable: bool,
    /// The heap to read in a file that holds several, from 1. `None` reads
    /// the one chosen for the process.
    pub heap_number: Option<u32>,
}

/// Parse an HPROF binary from a byte slice into an [`ObjectGraph`].
pub fn parse_hprof(data: &[u8]) -> CoreResult<ObjectGraph> {
    parse_hprof_controlled(data, &NoopOperationObserver)
}

/// Parse an HPROF binary while reporting bounded byte progress.
pub fn parse_hprof_controlled(
    data: &[u8],
    observer: &dyn OperationObserver,
) -> CoreResult<ObjectGraph> {
    parse_hprof_with_options_controlled(data, ParseOptions::default(), observer)
}

/// Parse an HPROF binary from a byte slice into an [`ObjectGraph`] with explicit options.
pub fn parse_hprof_with_options(data: &[u8], options: ParseOptions) -> CoreResult<ObjectGraph> {
    parse_hprof_with_options_controlled(data, options, &NoopOperationObserver)
}

/// Parse an HPROF binary with explicit options and bounded byte progress.
pub fn parse_hprof_with_options_controlled(
    data: &[u8],
    options: ParseOptions,
    observer: &dyn OperationObserver,
) -> CoreResult<ObjectGraph> {
    let mut cursor = Cursor::new(data);
    let mut graph = parse_hprof_reader(&mut cursor, options, observer, data.len() as u64, None)?;
    graph.objects.values = Values::memory(data, graph.heaps.number());
    Ok(graph)
}

/// Parse an HPROF file into an [`ObjectGraph`].
pub fn parse_hprof_file(path: &str) -> CoreResult<ObjectGraph> {
    parse_hprof_file_controlled(path, &NoopOperationObserver)
}

/// Parse an HPROF file while reporting bounded byte progress.
pub fn parse_hprof_file_controlled(
    path: &str,
    observer: &dyn OperationObserver,
) -> CoreResult<ObjectGraph> {
    parse_hprof_file_with_options_controlled(path, ParseOptions::default(), observer)
}

/// Parse an HPROF file into an [`ObjectGraph`] with explicit options.
pub fn parse_hprof_file_with_options(path: &str, options: ParseOptions) -> CoreResult<ObjectGraph> {
    parse_hprof_file_with_options_controlled(path, options, &NoopOperationObserver)
}

/// Parse an HPROF file with explicit options and bounded byte progress.
pub fn parse_hprof_file_with_options_controlled(
    path: &str,
    options: ParseOptions,
    observer: &dyn OperationObserver,
) -> CoreResult<ObjectGraph> {
    // Before reading, so that a later change to the file is seen.
    let stamp = values::stamp(Path::new(path));
    let mut reader = DumpReader::open(Path::new(path))?;
    let total_bytes = reader.file_length;
    let packed_read = reader.packed_read.clone();
    let mut graph = parse_hprof_reader(&mut reader, options, observer, total_bytes, packed_read)?;
    graph.objects.values = Values::file(Path::new(path), stamp, graph.heaps.number());
    Ok(graph)
}

// ── Internal parser state ──────────────────────────────────────────

/// Intermediate class info before names are resolved.
struct RawClassInfo {
    super_class_id: ClassId,
    instance_fields: Vec<RawFieldDescriptor>,
    /// Static fields that hold a reference, and the bytes of all the others.
    static_ref_count: u64,
    static_primitive_bytes: u64,
}

#[derive(Clone)]
struct RawFieldDescriptor {
    name_string_id: u64,
    field_type: u8,
}

struct ParserState {
    graph: ObjectGraph,
    raw_classes: HashMap<ClassId, RawClassInfo>,
    /// The name string of each class object, from the LOAD_CLASS records.
    class_names: HashMap<ClassId, u64>,
    /// Cache of fully-resolved field layouts, in instance dump order.
    layout_cache: HashMap<ClassId, Vec<RawFieldDescriptor>>,
    /// Address and uncompressed end of the last object array read.
    previous_array: (ObjectId, u64),
    /// The JVM stored references in 4 bytes although ids take 8.
    compressed_oops: bool,
    /// Instances read before their class, with their field data.
    pending_instances: Vec<(ObjectId, Vec<u8>)>,
    /// Buffer for the field data of one instance.
    scratch: Vec<u8>,
}

pub(super) struct ParserProgress<'a> {
    observer: &'a dyn OperationObserver,
    started: Instant,
    total_bytes: u64,
    /// For a gzip dump, how far into the file the parse has read: progress is
    /// in bytes of the file.
    packed_read: Option<Arc<AtomicU64>>,
    last_completed: u64,
    last_percent: u64,
    last_emit: Instant,
}

impl<'a> ParserProgress<'a> {
    pub(super) fn new(
        observer: &'a dyn OperationObserver,
        total_bytes: u64,
        packed_read: Option<Arc<AtomicU64>>,
    ) -> Self {
        let now = Instant::now();
        Self {
            observer,
            started: now,
            total_bytes,
            packed_read,
            last_completed: 0,
            last_percent: 0,
            last_emit: now,
        }
    }

    pub(super) fn report(&mut self, completed: u64, force: bool) {
        let completed = self
            .packed_read
            .as_ref()
            .map_or(completed, |read| read.load(Ordering::Relaxed))
            .min(self.total_bytes);
        let percent = completed
            .saturating_mul(100)
            .checked_div(self.total_bytes)
            .unwrap_or(100);
        let now = Instant::now();
        let should_emit = force
            || percent > self.last_percent
            || now.duration_since(self.last_emit) >= PROGRESS_INTERVAL;
        if !should_emit || completed < self.last_completed {
            return;
        }

        operation::report(
            self.observer,
            OperationProgressSnapshot {
                phase: OperationPhase::Parsing,
                completed: Some(completed),
                total: Some(self.total_bytes),
                unit: Some("bytes".to_string()),
                indeterminate: false,
                elapsed_ms: self.started.elapsed().as_millis() as u64,
            },
        );
        self.last_completed = completed;
        self.last_percent = percent;
        self.last_emit = now;
    }
}

fn parse_hprof_reader<R: Read>(
    reader: &mut R,
    options: ParseOptions,
    observer: &dyn OperationObserver,
    total_bytes: u64,
    packed_read: Option<Arc<AtomicU64>>,
) -> CoreResult<ObjectGraph> {
    let mut progress = ParserProgress::new(observer, total_bytes, packed_read);
    progress.report(0, true);
    ensure_not_cancelled(observer)?;

    // ── Header ─────────────────────────────────────────────────────
    // Read null-terminated format string.
    let mut header_bytes: Vec<u8> = Vec::new();
    let mut header_len = 0usize;
    loop {
        let b = reader.read_u8()?;
        if b == 0 {
            break;
        }
        header_bytes.push(b);
        header_len += 1;
        if header_len > 1024 {
            return Err(CoreError::InvalidInput(
                "HPROF header exceeded expected length".into(),
            ));
        }
    }

    let id_size = reader.read_u32::<BigEndian>()? as u8;
    let timestamp = reader.read_u64::<BigEndian>()?;
    let mut completed_bytes = header_len as u64 + 1 + 4 + 8;

    if !matches!(id_size, 4 | 8) {
        return Err(CoreError::InvalidInput(format!(
            "unsupported HPROF identifier size: {id_size}"
        )));
    }

    let mut state = ParserState {
        graph: ObjectGraph::new(id_size),
        raw_classes: HashMap::new(),
        class_names: HashMap::new(),
        layout_cache: HashMap::new(),
        previous_array: (0, 0),
        compressed_oops: false,
        pending_instances: Vec::new(),
        scratch: Vec::new(),
    };
    state.graph.taken_millis = timestamp;

    // ── Top-level record loop ──────────────────────────────────────
    let wanted = match options.heap_number {
        Some(number) => number,
        None => heaps::selected_heap()?,
    };
    let mut counter = HeapCounter::new(wanted);
    loop {
        ensure_not_cancelled(observer)?;
        let tag = match reader.read_u8() {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        };
        let time_delta = reader.read_u32::<BigEndian>()?;
        let length = reader.read_u32::<BigEndian>()?;

        match tag {
            TAG_STRING_IN_UTF8 => read_string(reader, &mut state, length, counter.passed())?,
            TAG_LOAD_CLASS => read_load_class(reader, &mut state, id_size, counter.passed())?,
            TAG_STACK_FRAME => {
                read_stack_frame(reader, &mut state, id_size, length, counter.passed())?
            }
            TAG_STACK_TRACE => {
                read_stack_trace(reader, &mut state, id_size, length, counter.passed())?
            }
            TAG_HEAP_DUMP | TAG_HEAP_DUMP_SEGMENT => {
                if counter.dump_record(tag, time_delta) {
                    read_heap_dump(reader, &mut state, id_size, length, observer)?;
                } else {
                    skip_bytes(reader, length as u64)?;
                }
            }
            TAG_HEAP_DUMP_END => {
                counter.end_record();
                skip_bytes(reader, length as u64)?;
            }
            _ => skip_bytes(reader, length as u64)?,
        }
        completed_bytes = completed_bytes.saturating_add(9 + u64::from(length));
        progress.report(completed_bytes, false);
    }

    state.graph.heaps = counter.finish()?;
    ensure_not_cancelled(observer)?;
    progress.report(total_bytes, true);
    let started = Instant::now();
    let step =
        |done| operation::report_step(observer, OperationPhase::BuildingGraph, started, done, 5);
    step(0);
    state.graph.objects.sort();
    decode_pending_instances(&mut state);

    // ── Post-processing: resolve class names ───────────────────────
    resolve_class_names(&mut state, observer)?;
    ensure_not_cancelled(observer)?;
    step(1);
    classify_primitive_arrays(&mut state.graph);
    add_class_objects(&mut state.graph);
    set_shallow_sizes(&mut state, observer);
    ensure_not_cancelled(observer)?;
    link_thread_locals(&mut state.graph);
    step(2);
    // No object or reference is added from here on.
    state
        .graph
        .objects
        .number_references(|| observer.is_cancelled());
    ensure_not_cancelled(observer)?;
    step(3);
    // Needs every edge and shallow size, so it comes last.
    handle_unreachable(&mut state.graph, options.keep_unreachable);
    ensure_not_cancelled(observer)?;
    step(4);
    state.graph.objects.spill();
    // The dominator tree has the same addresses.
    state.graph.objects.share_ids();
    step(5);

    Ok(state.graph)
}

// ── Top-level record readers ───────────────────────────────────────

/// Put a record's value under its id. A record after the wanted heap does not
/// replace one read before it.
fn put<K: std::hash::Hash + Eq, V>(map: &mut HashMap<K, V>, key: K, value: V, passed: bool) {
    if passed {
        map.entry(key).or_insert(value);
    } else {
        map.insert(key, value);
    }
}

fn read_string<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    length: u32,
    passed: bool,
) -> CoreResult<()> {
    let id_size = state.graph.identifier_size;
    if length < u32::from(id_size) {
        return Err(CoreError::InvalidInput(
            "STRING_IN_UTF8 record shorter than identifier".into(),
        ));
    }
    let id = read_id(reader, id_size)?;
    let str_len = length as usize - id_size as usize;
    let mut buf = vec![0u8; str_len];
    reader.read_exact(&mut buf)?;
    let value = decode_name(buf);
    put(&mut state.graph.strings, id, value, passed);
    Ok(())
}

fn read_load_class<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    id_size: u8,
    passed: bool,
) -> CoreResult<()> {
    let serial = reader.read_u32::<BigEndian>()?;
    let class_obj_id = read_id(reader, id_size)?;
    let _stack_serial = reader.read_u32::<BigEndian>()?;
    let name_string_id = read_id(reader, id_size)?;
    put(&mut state.class_names, class_obj_id, name_string_id, passed);
    let class = LoadedClass {
        serial,
        class_obj_id,
        name_string_id,
    };
    put(&mut state.graph.loaded_classes, serial, class, passed);
    Ok(())
}

fn read_stack_frame<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    id_size: u8,
    length: u32,
    passed: bool,
) -> CoreResult<()> {
    let mut body = vec![0u8; length as usize];
    reader.read_exact(&mut body)?;
    let mut cursor = Cursor::new(body);

    let frame_id = read_id(&mut cursor, id_size)?;
    let method_name_id = read_id(&mut cursor, id_size)?;
    let signature_id = read_id(&mut cursor, id_size)?;
    let source_file_id = read_id(&mut cursor, id_size)?;
    let class_serial = cursor.read_u32::<BigEndian>()?;
    let line_number = cursor.read_i32::<BigEndian>()?;

    let method_name = state
        .graph
        .strings
        .get(&method_name_id)
        .cloned()
        .unwrap_or_else(|| format!("<unknown_method_{method_name_id}>"));
    let signature = state
        .graph
        .strings
        .get(&signature_id)
        .cloned()
        .unwrap_or_default();
    let class_name = state
        .graph
        .loaded_classes
        .get(&class_serial)
        .and_then(|loaded_class| state.graph.strings.get(&loaded_class.name_string_id))
        .map(|name| java_class_name(name))
        .unwrap_or_else(|| format!("<unknown_class_serial_{class_serial}>"));
    let source_file = if source_file_id == 0 {
        None
    } else {
        state.graph.strings.get(&source_file_id).cloned()
    };

    put(
        &mut state.graph.stack_frames,
        frame_id,
        StackFrame {
            frame_id,
            method_name,
            signature,
            class_name,
            source_file,
            line_number,
        },
        passed,
    );

    Ok(())
}

fn read_stack_trace<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    id_size: u8,
    length: u32,
    passed: bool,
) -> CoreResult<()> {
    let mut body = vec![0u8; length as usize];
    reader.read_exact(&mut body)?;
    let mut cursor = Cursor::new(body);

    let serial = cursor.read_u32::<BigEndian>()?;
    let thread_serial = cursor.read_u32::<BigEndian>()?;
    let frame_count = cursor.read_u32::<BigEndian>()?;
    let mut frame_ids = Vec::with_capacity(frame_count as usize);
    for _ in 0..frame_count {
        frame_ids.push(read_id(&mut cursor, id_size)?);
    }

    put(
        &mut state.graph.stack_traces,
        serial,
        StackTrace {
            serial,
            thread_serial,
            frame_ids,
        },
        passed,
    );

    Ok(())
}

// ── Heap-dump record ───────────────────────────────────────────────

fn read_heap_dump<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    id_size: u8,
    length: u32,
    observer: &dyn OperationObserver,
) -> CoreResult<()> {
    // Read the entire segment into memory so we can use a bounded cursor.
    let mut segment_data = vec![0u8; length as usize];
    reader.read_exact(&mut segment_data)?;
    let mut cursor = Cursor::new(segment_data);
    let segment_len = length as u64;

    let mut sub_record_count = 0usize;
    while cursor.position() < segment_len {
        if sub_record_count.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        let sub_tag = cursor.read_u8()?;
        parse_heap_sub_record(&mut cursor, state, id_size, sub_tag)?;
        sub_record_count += 1;
    }
    Ok(())
}

fn parse_heap_sub_record<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    id_size: u8,
    sub_tag: u8,
) -> CoreResult<()> {
    match sub_tag {
        // ── GC roots ───────────────────────────────────────────────
        SUB_ROOT_JNI_GLOBAL => {
            let object_id = read_id(reader, id_size)?;
            let _referer = read_id(reader, id_size)?;
            state.graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::JniGlobal,
            });
        }
        SUB_ROOT_JNI_LOCAL => {
            let object_id = read_id(reader, id_size)?;
            let thread_serial = reader.read_u32::<BigEndian>()?;
            let frame = reader.read_u32::<BigEndian>()?;
            state.graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::JniLocal {
                    thread_serial,
                    frame,
                },
            });
        }
        SUB_ROOT_JAVA_FRAME => {
            let object_id = read_id(reader, id_size)?;
            let thread_serial = reader.read_u32::<BigEndian>()?;
            let frame = reader.read_u32::<BigEndian>()?;
            state.graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::JavaFrame {
                    thread_serial,
                    frame,
                },
            });
        }
        SUB_ROOT_NATIVE_STACK => {
            let object_id = read_id(reader, id_size)?;
            let thread_serial = reader.read_u32::<BigEndian>()?;
            state.graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::NativeStack { thread_serial },
            });
        }
        SUB_ROOT_STICKY_CLASS => {
            let object_id = read_id(reader, id_size)?;
            state.graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::StickyClass,
            });
        }
        SUB_ROOT_THREAD_BLOCK => {
            let object_id = read_id(reader, id_size)?;
            let thread_serial = reader.read_u32::<BigEndian>()?;
            state.graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::ThreadBlock { thread_serial },
            });
        }
        SUB_ROOT_MONITOR_USED => {
            let object_id = read_id(reader, id_size)?;
            state.graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::MonitorUsed,
            });
        }
        SUB_ROOT_THREAD_OBJECT => {
            let object_id = read_id(reader, id_size)?;
            let thread_serial = reader.read_u32::<BigEndian>()?;
            let stack_trace_serial = reader.read_u32::<BigEndian>()?;
            state.graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::ThreadObject {
                    thread_serial,
                    stack_trace_serial,
                },
            });
        }
        SUB_ROOT_UNKNOWN
        | SUB_ROOT_INTERNED_STRING
        | SUB_ROOT_FINALIZING
        | SUB_ROOT_DEBUGGER
        | SUB_ROOT_REFERENCE_CLEANUP
        | SUB_ROOT_VM_INTERNAL
        | SUB_ROOT_UNREACHABLE
        | SUB_ROOT_JNI_MONITOR => {
            let object_id = read_id(reader, id_size)?;
            if sub_tag == SUB_ROOT_JNI_MONITOR {
                // thread serial and stack depth
                reader.read_u64::<BigEndian>()?;
            }
            state.graph.gc_roots.push(GcRoot {
                object_id,
                root_type: GcRootType::Unknown(sub_tag),
            });
        }
        // Non-root pseudo sub-records
        SUB_HEAP_DUMP_INFO => {
            // u32 heap type + id name
            reader.read_u32::<BigEndian>()?;
            let _name_id = read_id(reader, id_size)?;
        }
        SUB_PRIMITIVE_ARRAY_NODATA => {
            let _id = read_id(reader, id_size)?;
            reader.read_u32::<BigEndian>()?; // stack serial
            reader.read_u32::<BigEndian>()?; // elements
            reader.read_u8()?; // element type
        }

        // ── Class dump ─────────────────────────────────────────────
        SUB_CLASS_DUMP => {
            parse_class_dump(reader, state, id_size)?;
        }

        // ── Instance dump ──────────────────────────────────────────
        SUB_INSTANCE_DUMP => {
            parse_instance_dump(reader, state, id_size)?;
        }

        // ── Object array dump ──────────────────────────────────────
        SUB_OBJ_ARRAY_DUMP => {
            parse_obj_array_dump(reader, state, id_size)?;
        }

        // ── Primitive array dump ───────────────────────────────────
        SUB_PRIM_ARRAY_DUMP => {
            parse_prim_array_dump(reader, state, id_size)?;
        }

        _ => {
            return Err(CoreError::Unsupported(format!(
                "unsupported HEAP_DUMP sub-tag 0x{sub_tag:02X}"
            )));
        }
    }
    Ok(())
}

// ── Sub-record parsers ─────────────────────────────────────────────

fn parse_class_dump<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    id_size: u8,
) -> CoreResult<()> {
    let class_obj_id = read_id(reader, id_size)?;
    let _stack_serial = reader.read_u32::<BigEndian>()?;
    let super_class_id = read_id(reader, id_size)?;
    let class_loader_id = read_id(reader, id_size)?;
    // signers, protection domain, reserved1, reserved2
    for _ in 0..4 {
        let _ = read_id(reader, id_size)?;
    }
    let instance_size = reader.read_u32::<BigEndian>()?;

    // Constant pool
    let cp_count = reader.read_u16::<BigEndian>()?;
    for _ in 0..cp_count {
        let _index = reader.read_u16::<BigEndian>()?;
        let ty = reader.read_u8()?;
        skip_field_value(reader, ty, id_size)?;
    }

    // Static fields
    let sf_count = reader.read_u16::<BigEndian>()?;
    let mut static_references = Vec::new();
    let mut statics = Vec::with_capacity(usize::from(sf_count));
    let (mut static_ref_count, mut static_primitive_bytes) = (0, 0);
    for _ in 0..sf_count {
        let name_id = read_id(reader, id_size)?;
        let ty = reader.read_u8()?;
        let name = state
            .graph
            .strings
            .get(&name_id)
            .cloned()
            .unwrap_or_default();
        let value = match field_value_size(ty, id_size) {
            Some(width) => {
                let mut bytes = [0; 8];
                let bytes = &mut bytes[..usize::from(width).min(8)];
                reader.read_exact(bytes)?;
                read_field_value(bytes, ty, id_size)
            }
            None => {
                skip_field_value(reader, ty, id_size)?;
                None
            }
        };
        if ty == field_types::OBJECT {
            static_ref_count += 1;
            if let Some(FieldValue::ObjectRef(Some(id))) = value {
                static_references.push(id);
            }
        } else {
            static_primitive_bytes += u64::from(field_value_size(ty, id_size).unwrap_or(0));
        }
        // java.lang.StringUTF16 says which byte order its `byte[]` strings use.
        if name == "HI_BYTE_SHIFT" {
            if let Some(FieldValue::Int(shift)) = value {
                state.graph.utf16_big_endian = shift == 8;
            }
        }
        if let Some(value) = value {
            statics.push((name, value));
        }
    }

    // Instance fields
    let if_count = reader.read_u16::<BigEndian>()?;
    let mut instance_fields = Vec::with_capacity(if_count as usize);
    for _ in 0..if_count {
        let name_string_id = read_id(reader, id_size)?;
        let field_type = reader.read_u8()?;
        instance_fields.push(RawFieldDescriptor {
            name_string_id,
            field_type,
        });
    }

    state.raw_classes.insert(
        class_obj_id,
        RawClassInfo {
            super_class_id,
            instance_fields,
            static_ref_count,
            static_primitive_bytes,
        },
    );

    state.graph.statics.insert(class_obj_id, statics);

    // Also insert a preliminary ClassInfo into the graph so instance parsing
    // can look up instance_size. Names are resolved later.
    state.graph.classes.insert(
        class_obj_id,
        ClassInfo {
            class_obj_id,
            super_class_id,
            class_loader_id,
            instance_size,
            name: None,
            instance_fields: Vec::new(), // filled during name resolution
            static_references,
        },
    );

    Ok(())
}

fn parse_instance_dump<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    id_size: u8,
) -> CoreResult<()> {
    let object_id = read_id(reader, id_size)?;
    let _stack_serial = reader.read_u32::<BigEndian>()?;
    let class_id = read_id(reader, id_size)?;
    let data_len = reader.read_u32::<BigEndian>()?;

    let mut data = std::mem::take(&mut state.scratch);
    data.clear();
    data.resize(data_len as usize, 0);
    reader.read_exact(&mut data)?;

    // The HPROF agent writes many instances before their class dump. Those are
    // decoded once every record is read.
    if layout_is_known(&state.raw_classes, class_id) {
        for target in instance_references(state, class_id, &data) {
            state.graph.objects.push_reference(target);
        }
    } else {
        state.pending_instances.push((object_id, data.clone()));
    }

    state.scratch = data;

    state.graph.objects.push(
        object_id,
        class_id,
        // Instance data length until set_shallow_sizes() runs.
        u64::from(data_len),
        ObjectKind::Instance,
    );
    Ok(())
}

/// True when the class and all its superclasses have been read.
fn layout_is_known(raw_classes: &HashMap<ClassId, RawClassInfo>, mut class_id: ClassId) -> bool {
    while class_id != 0 {
        match raw_classes.get(&class_id) {
            Some(raw) => class_id = raw.super_class_id,
            None => return false,
        }
    }
    true
}

/// The non-null references in an instance's field data.
fn instance_references(state: &mut ParserState, class_id: ClassId, data: &[u8]) -> Vec<ObjectId> {
    let id_size = state.graph.identifier_size;
    let layout = resolve_layout(&state.raw_classes, &mut state.layout_cache, class_id);
    let mut references = Vec::new();
    let mut offset = 0usize;
    for field in layout.iter().flatten() {
        let Some(width) = field_value_size(field.field_type, id_size) else {
            break;
        };
        let Some(value) = data.get(offset..offset + width as usize) else {
            break;
        };
        if field.field_type == field_types::OBJECT {
            let ref_id = read_id_from_slice(value);
            if ref_id != 0 {
                references.push(ref_id);
            }
        }
        offset += width as usize;
    }
    references
}

fn decode_pending_instances(state: &mut ParserState) {
    for (object_id, data) in std::mem::take(&mut state.pending_instances) {
        let Some(row) = state.graph.objects.number_of(object_id) else {
            continue;
        };
        let object = state.graph.objects.get(&object_id).expect("numbered above");
        // A later record of the address may have brought its own references.
        if !object.references.is_empty() {
            continue;
        }
        let references = instance_references(state, object.class_id, &data);
        state.graph.objects.extend_references(row, references);
    }
}

fn parse_obj_array_dump<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    id_size: u8,
) -> CoreResult<()> {
    let array_id = read_id(reader, id_size)?;
    let _stack_serial = reader.read_u32::<BigEndian>()?;
    let num_elements = reader.read_u32::<BigEndian>()?;
    let array_class_id = read_id(reader, id_size)?;

    for _ in 0..num_elements {
        let elem = read_id(reader, id_size)?;
        if elem != 0 {
            state.graph.objects.push_reference(elem);
        }
    }

    // HotSpot writes objects in address order, so an array that starts inside
    // the uncompressed extent of the one before it has 4-byte references.
    let (previous, uncompressed_end) = state.previous_array;
    if id_size == 8 && array_id > previous && array_id < uncompressed_end {
        state.compressed_oops = true;
    }
    state.previous_array = (
        array_id,
        array_id.saturating_add(16 + u64::from(num_elements) * 8),
    );

    state.graph.objects.push(
        array_id,
        array_class_id,
        0,
        ObjectKind::ObjectArray {
            length: num_elements,
        },
    );
    Ok(())
}

fn parse_prim_array_dump<R: Read>(
    reader: &mut R,
    state: &mut ParserState,
    id_size: u8,
) -> CoreResult<()> {
    let array_id = read_id(reader, id_size)?;
    let _stack_serial = reader.read_u32::<BigEndian>()?;
    let num_elements = reader.read_u32::<BigEndian>()?;
    let element_type = reader.read_u8()?;

    let elem_width = field_value_size(element_type, id_size).unwrap_or(0) as u64;
    let total_data = num_elements as u64 * elem_width;
    skip_bytes(reader, total_data)?;

    state.graph.objects.push(
        array_id,
        0,
        0,
        ObjectKind::PrimitiveArray {
            element_type,
            length: num_elements,
        },
    );
    Ok(())
}

// ── Post-processing ────────────────────────────────────────────────

fn resolve_class_names(
    state: &mut ParserState,
    observer: &dyn OperationObserver,
) -> CoreResult<()> {
    // Build a map: class_obj_id → name, from the LOAD_CLASS records.
    let mut class_names: HashMap<ClassId, String> = HashMap::new();
    for (index, (&class_id, name_id)) in state.class_names.iter().enumerate() {
        if index.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        if let Some(name) = state.graph.strings.get(name_id) {
            class_names.insert(class_id, java_class_name(name));
        }
    }

    // Resolve names and build proper FieldDescriptor lists.
    for (index, (&class_id, raw)) in state.raw_classes.iter().enumerate() {
        if index.is_multiple_of(CANCELLATION_CHECK_INTERVAL) {
            ensure_not_cancelled(observer)?;
        }
        if let Some(ci) = state.graph.classes.get_mut(&class_id) {
            ci.name = class_names.get(&class_id).cloned();
            ci.instance_fields = raw
                .instance_fields
                .iter()
                .map(|f| FieldDescriptor {
                    name: state.graph.strings.get(&f.name_string_id).cloned(),
                    field_type: f.field_type,
                })
                .collect();
        }
    }
    Ok(())
}

/// PRIM_ARRAY_DUMP names only an element type: find the array class it means.
/// An array whose class the dump does not hold keeps class id 0.
fn classify_primitive_arrays(graph: &mut ObjectGraph) {
    let classes: HashMap<&str, ClassId> = graph
        .classes
        .values()
        .filter_map(|class| Some((class.name.as_deref()?, class.class_obj_id)))
        .collect();
    for row in 0..graph.objects.len() {
        let ObjectKind::PrimitiveArray { element_type, .. } = graph.objects.kind(row) else {
            continue;
        };
        let name = match element_type {
            field_types::BOOLEAN => "boolean[]",
            field_types::CHAR => "char[]",
            field_types::FLOAT => "float[]",
            field_types::DOUBLE => "double[]",
            field_types::BYTE => "byte[]",
            field_types::SHORT => "short[]",
            field_types::INT => "int[]",
            field_types::LONG => "long[]",
            _ => continue,
        };
        let class_id = classes.get(name).copied().unwrap_or(0);
        graph.objects.set_class(row, class_id);
    }
}

/// Make every class a node of the graph, referencing its superclass, class
/// loader and static fields.
fn add_class_objects(graph: &mut ObjectGraph) {
    let find = |graph: &ObjectGraph, wanted: &str| {
        graph
            .classes
            .values()
            .find(|class| class.name.as_deref() == Some(wanted))
            .map(|class| class.class_obj_id)
    };
    // A dump without java.lang.Class cannot say what a class object is.
    let Some(class_class) = find(graph, "java.lang.Class") else {
        return;
    };

    // A class without an INSTANCE_DUMP of its own gets an object. So does the
    // bootstrap loader, which has id 0 and no record.
    let loader = find(graph, "java.lang.ClassLoader")
        .filter(|_| !graph.objects.contains_key(&0))
        .map(|loader_class| (0, loader_class));
    let missing: Vec<(ObjectId, ClassId)> = graph
        .classes
        .keys()
        .filter(|id| !graph.objects.contains_key(id))
        .map(|&id| (id, class_class))
        .chain(loader)
        .collect();
    for (id, class_id) in missing {
        graph.objects.push(id, class_id, 0, ObjectKind::Instance);
    }
    graph.objects.sort();

    for class in graph.classes.values() {
        let row = graph
            .objects
            .number_of(class.class_obj_id)
            .expect("added above");
        let superclass = (class.super_class_id != 0).then_some(class.super_class_id);
        // Some dumps also hold an INSTANCE_DUMP for a class object: its field
        // references stay.
        graph.objects.extend_references(
            row,
            superclass
                .into_iter()
                .chain([class.class_loader_id])
                .chain(class.static_references.iter().copied()),
        );
    }

    // Older dumps mark no class as a root: take those of the bootstrap loader.
    if !graph
        .gc_roots
        .iter()
        .any(|root| root.root_type == GcRootType::StickyClass)
    {
        let system_classes = graph.classes.values().filter(|class| {
            class.class_loader_id == 0 && !class.name.as_deref().is_some_and(|n| n.ends_with("[]"))
        });
        let roots: Vec<GcRoot> = system_classes
            .map(|class| GcRoot {
                object_id: class.class_obj_id,
                root_type: GcRootType::StickyClass,
            })
            .collect();
        graph.gc_roots.extend(roots);
    }
}

/// Sizes as the JVM laid objects out: a header of one pointer and one
/// reference, references of 4 bytes under compressed oops, and every object
/// rounded up to the alignment the addresses show.
fn set_shallow_sizes(state: &mut ParserState, observer: &dyn OperationObserver) {
    let id_size = state.graph.identifier_size;
    let pointer = u64::from(id_size);
    let reference = if state.compressed_oops { 4 } else { pointer };
    state.graph.reference_size = reference as u8;
    let align = object_alignment(&state.graph);
    let header = pointer + reference;
    let width = |ty: u8| match ty {
        field_types::OBJECT => reference,
        _ => u64::from(field_value_size(ty, id_size).unwrap_or(0)),
    };

    let mut instance_sizes: HashMap<ClassId, u64> = HashMap::new();
    for &class_id in state.raw_classes.keys() {
        // Superclass chain, stopping at java.lang.Object, whose size is the header.
        let mut chain = Vec::new();
        let mut current = class_id;
        while let Some(raw) = state.raw_classes.get(&current) {
            if raw.super_class_id == 0 || chain.len() > state.raw_classes.len() {
                break;
            }
            chain.push(raw);
            current = raw.super_class_id;
        }
        // Each class's own fields are padded to a reference boundary.
        let size = chain.iter().rev().fold(header, |size, raw| {
            let own: u64 = raw
                .instance_fields
                .iter()
                .map(|f| width(f.field_type))
                .sum();
            (size + own).next_multiple_of(reference)
        });
        instance_sizes.insert(class_id, size.next_multiple_of(align));
    }

    // By place in the class list: a lookup by id for each object is slow.
    let sizes: Vec<Option<u64>> = state
        .graph
        .objects
        .class_list()
        .iter()
        .map(|class_id| instance_sizes.get(class_id).copied())
        .collect();

    for row in 0..state.graph.objects.len() {
        // Tens of millions of objects take seconds. The caller tells why the
        // sizes are not all there.
        if row % 65_536 == 0 && observer.is_cancelled() {
            return;
        }
        let objects = &state.graph.objects;
        let size = match objects.kind(row) {
            // An instance of a class the dump does not describe: all that is
            // known is the length of its data.
            ObjectKind::Instance => sizes[objects.class_place(row)].unwrap_or_else(|| {
                (header + objects.shallow_size(row))
                    .next_multiple_of(reference)
                    .next_multiple_of(align)
            }),
            ObjectKind::ObjectArray { length } => {
                (header + 4 + u64::from(length) * reference).next_multiple_of(align)
            }
            ObjectKind::PrimitiveArray {
                element_type,
                length,
            } => ((header + 4).next_multiple_of(reference)
                + u64::from(length) * width(element_type))
            .next_multiple_of(align),
        };
        state.graph.objects.set_shallow_size(row, size);
    }

    // A class object's size is that of its static fields.
    for (&class_id, raw) in &state.raw_classes {
        if let Some(row) = state.graph.objects.number_of(class_id) {
            let statics = raw.static_ref_count * reference + raw.static_primitive_bytes;
            state
                .graph
                .objects
                .set_shallow_size(row, statics.next_multiple_of(align));
        }
    }
}

/// The largest power of the JVM's alignment the addresses agree on: the GCD of
/// their distances, kept between 8 and 256 bytes.
fn object_alignment(graph: &ObjectGraph) -> u64 {
    let ids = graph.objects.keys().chain(graph.classes.keys());
    let mut addresses = ids.copied().filter(|&id| id != 0);
    let Some(first) = addresses.next() else {
        return 8;
    };
    let mut align = 0;
    for address in addresses {
        let mut distance = address.abs_diff(first);
        while distance != 0 {
            (align, distance) = (distance, align % distance);
        }
        if align != 0 && align <= 8 {
            break;
        }
    }
    align.clamp(8, 256)
}

/// A thread object references what its stack holds.
fn link_thread_locals(graph: &mut ObjectGraph) {
    let threads: HashMap<u32, ObjectId> = graph.threads().collect();
    let locals: Vec<(ObjectId, ObjectId)> = graph
        .gc_roots
        .iter()
        .filter_map(|root| {
            let thread = threads.get(&root.root_type.thread_context()?)?;
            Some((*thread, root.object_id))
        })
        .collect();
    for (thread, local) in locals {
        if let Some(row) = graph.objects.number_of(thread) {
            graph.objects.extend_references(row, [local]);
        }
    }
}

// ── Layout resolution (inherited fields) ───────────────────────────

fn resolve_layout(
    raw_classes: &HashMap<ClassId, RawClassInfo>,
    cache: &mut HashMap<ClassId, Vec<RawFieldDescriptor>>,
    class_id: ClassId,
) -> Option<Vec<RawFieldDescriptor>> {
    if let Some(cached) = cache.get(&class_id) {
        return Some(cached.clone());
    }

    let raw = raw_classes.get(&class_id)?;
    // HPROF instance data holds the class's own fields, then its superclass's.
    let mut fields = raw.instance_fields.clone();
    if raw.super_class_id != 0 {
        if let Some(super_fields) = resolve_layout(raw_classes, cache, raw.super_class_id) {
            fields.extend(super_fields);
        }
    }

    cache.insert(class_id, fields.clone());
    Some(fields)
}

// ── Low-level read helpers ─────────────────────────────────────────

pub(super) fn read_id<R: Read>(reader: &mut R, id_size: u8) -> CoreResult<u64> {
    match id_size {
        4 => Ok(u64::from(reader.read_u32::<BigEndian>()?)),
        8 => Ok(reader.read_u64::<BigEndian>()?),
        _ => Err(CoreError::InvalidInput(format!(
            "unsupported id_size: {id_size}"
        ))),
    }
}

fn read_id_from_slice(buf: &[u8]) -> u64 {
    let mut value = 0u64;
    for &byte in buf {
        value = (value << 8) | u64::from(byte);
    }
    value
}

fn skip_field_value<R: Read>(reader: &mut R, ty: u8, id_size: u8) -> CoreResult<()> {
    let width = field_value_size(ty, id_size).unwrap_or(0);
    skip_bytes(reader, u64::from(width))
}

fn skip_bytes<R: Read>(reader: &mut R, len: u64) -> CoreResult<()> {
    let mut remaining = len;
    let mut buffer = [0u8; 8 * 1024];
    while remaining > 0 {
        let to_read = buffer.len().min(remaining as usize);
        reader.read_exact(&mut buffer[..to_read])?;
        remaining -= to_read as u64;
    }
    Ok(())
}

// ── Tests ──────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hprof::test_fixtures::{
        build_segment_fixture, build_simple_fixture, HeapDumpBuilder, HprofBuilder,
    };
    use crate::{OperationObserver, OperationPhase, OperationProgressSnapshot};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    /// Most fixtures have no GC roots, so keep every object they hold.
    fn parse_hprof(data: &[u8]) -> CoreResult<ObjectGraph> {
        parse_hprof_with_options(
            data,
            ParseOptions {
                keep_unreachable: true,
                ..Default::default()
            },
        )
    }

    #[derive(Default)]
    struct RecordingObserver {
        events: Mutex<Vec<OperationProgressSnapshot>>,
    }

    impl OperationObserver for RecordingObserver {
        fn progress(&self, event: OperationProgressSnapshot) {
            self.events.lock().unwrap().push(event);
        }

        fn is_cancelled(&self) -> bool {
            false
        }
    }

    impl RecordingObserver {
        fn events(&self) -> Vec<OperationProgressSnapshot> {
            self.events.lock().unwrap().clone()
        }
    }

    #[derive(Default)]
    struct CancellingObserver {
        checks: AtomicUsize,
        events: Mutex<Vec<OperationProgressSnapshot>>,
    }

    impl OperationObserver for CancellingObserver {
        fn progress(&self, event: OperationProgressSnapshot) {
            self.events.lock().unwrap().push(event);
        }

        fn is_cancelled(&self) -> bool {
            self.checks.fetch_add(1, Ordering::AcqRel) + 1 >= 2
        }
    }

    fn encode_node_instance(next_id: u64, value: i32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&next_id.to_be_bytes());
        bytes.extend_from_slice(&value.to_be_bytes());
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes
    }

    #[test]
    fn test_tag_constants_match_hprof_spec() {
        // Verify tag constants match the HPROF binary format spec.
        // These were previously incorrect (0x0D/0x1C swap), causing the
        // binary parser to skip all heap data in real-world JVM dumps.
        assert_eq!(TAG_HEAP_DUMP, 0x0C);
        assert_eq!(TAG_HEAP_DUMP_SEGMENT, 0x1C);
    }

    #[test]
    fn test_parse_simple_fixture_header() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).expect("parse should succeed");
        assert_eq!(graph.identifier_size, 8);
    }

    #[test]
    fn operation_progress_is_bounded_monotonic_and_preserves_graph() {
        let data = build_simple_fixture();
        let legacy = parse_hprof(&data).expect("legacy parse should succeed");
        let observer = RecordingObserver::default();

        let options = ParseOptions {
            keep_unreachable: true,
            ..Default::default()
        };
        let controlled = parse_hprof_with_options_controlled(&data, options, &observer)
            .expect("controlled parse should succeed");
        let events = observer.events();
        let parsing = events
            .iter()
            .filter(|event| event.phase == OperationPhase::Parsing)
            .collect::<Vec<_>>();

        assert!(!parsing.is_empty(), "parser must emit byte progress");
        assert!(parsing.iter().all(|event| {
            event.unit.as_deref() == Some("bytes")
                && event.completed.is_some()
                && event.total == Some(data.len() as u64)
                && !event.indeterminate
                && event.completed <= event.total
        }));
        assert!(parsing.windows(2).all(|pair| {
            pair[0].completed.expect("bounded completion")
                <= pair[1].completed.expect("bounded completion")
        }));
        assert_eq!(
            parsing.last().and_then(|event| event.completed),
            Some(data.len() as u64)
        );
        assert_eq!(
            serde_json::to_value(controlled).unwrap(),
            serde_json::to_value(legacy).unwrap(),
            "controlled parsing must preserve the legacy graph"
        );
    }

    #[test]
    fn cancellation_stops_parser_before_success_payload() {
        let data = build_simple_fixture();
        let observer = CancellingObserver::default();

        let error = parse_hprof_controlled(&data, &observer)
            .expect_err("cancelled parsing must not return an object graph");

        assert!(matches!(error, CoreError::OperationCancelled));
        assert_eq!(observer.checks.load(Ordering::Acquire), 2);
        let events = observer.events.lock().unwrap();
        assert_eq!(
            events.len(),
            1,
            "cancelled parsing must not report completion"
        );
        assert_ne!(
            events.last().and_then(|event| event.completed),
            Some(data.len() as u64)
        );
    }

    #[test]
    fn test_parse_heap_dump_segment() {
        let data = build_segment_fixture();
        let graph = parse_hprof(&data).expect("segment parse should succeed");

        assert!(
            !graph.objects.is_empty(),
            "segment fixture should populate objects"
        );

        let node_class = graph
            .classes
            .get(&0x200)
            .expect("Node class should exist in segment fixture");
        assert_eq!(node_class.name.as_deref(), Some("com.example.Node"));
        assert_eq!(node_class.instance_fields.len(), 2);
    }

    #[test]
    fn test_parse_strings() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).unwrap();
        assert_eq!(graph.strings.get(&1).unwrap(), "java/lang/Object");
        assert_eq!(graph.strings.get(&2).unwrap(), "com/example/Node");
        assert_eq!(graph.strings.get(&3).unwrap(), "next");
        assert_eq!(graph.strings.get(&4).unwrap(), "value");
        assert_eq!(graph.strings.get(&5).unwrap(), "[Lcom/example/Node;");
        assert_eq!(graph.strings.len(), 5);
    }

    #[test]
    fn test_parse_loaded_classes() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).unwrap();
        assert_eq!(graph.loaded_classes.len(), 3);

        let lc1 = graph.loaded_classes.get(&1).unwrap();
        assert_eq!(lc1.class_obj_id, 0x100);
        assert_eq!(lc1.name_string_id, 1);

        let lc2 = graph.loaded_classes.get(&2).unwrap();
        assert_eq!(lc2.class_obj_id, 0x200);
        assert_eq!(lc2.name_string_id, 2);

        let lc3 = graph.loaded_classes.get(&3).unwrap();
        assert_eq!(lc3.class_obj_id, 0x300);
        assert_eq!(lc3.name_string_id, 5);
    }

    #[test]
    fn test_parse_class_info() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).unwrap();

        let node_class = graph.classes.get(&0x200).expect("Node class should exist");
        assert_eq!(node_class.super_class_id, 0x100);
        assert_eq!(node_class.instance_size, 16);
        assert_eq!(node_class.instance_fields.len(), 2);
        assert_eq!(node_class.name.as_deref(), Some("com.example.Node"));

        let f0 = &node_class.instance_fields[0];
        assert_eq!(f0.name.as_deref(), Some("next"));
        assert_eq!(f0.field_type, field_types::OBJECT);

        let f1 = &node_class.instance_fields[1];
        assert_eq!(f1.name.as_deref(), Some("value"));
        assert_eq!(f1.field_type, field_types::INT);
    }

    #[test]
    fn classes_are_nodes_and_thread_locals_hang_from_their_thread() {
        let mut builder = HprofBuilder::new(8);
        let names = [
            "java/lang/Object",
            "java/lang/Class",
            "java/lang/ClassLoader",
            "[B",
        ];
        for (i, name) in (1u64..).zip(names) {
            builder.add_string(i, name);
            builder.add_load_class(i as u32, i * 0x100, 0, i);
        }
        let mut heap = HeapDumpBuilder::new(8);
        heap.add_class_dump(0x100, 0, 0, &[])
            .add_class_dump(0x200, 0x100, 0, &[])
            .add_class_dump(0x300, 0x100, 0, &[])
            .add_class_dump(0x400, 0x100, 0, &[])
            .add_gc_root_thread_obj(0x1000, 7, 0)
            .add_gc_root_java_frame(0x2000, 7, 0)
            .add_instance_dump(0x1000, 0x100, &[])
            .add_prim_array_dump_bytes(0x2000, b"x");
        builder.add_heap_dump(heap.build());

        let graph = parse_hprof(&builder.build()).unwrap();

        let class = &graph.objects.get(&0x400).unwrap();
        assert_eq!(class.class_id, 0x200);
        assert_eq!(class.references().collect::<Vec<_>>(), vec![0x100, 0]);
        assert_eq!(graph.objects.get(&0).unwrap().class_id, 0x300);
        assert_eq!(graph.objects.get(&0x2000).unwrap().class_id, 0x400);
        assert_eq!(
            graph
                .objects
                .get(&0x1000)
                .unwrap()
                .references()
                .collect::<Vec<_>>(),
            vec![0x2000]
        );
        let roots = graph.root_object_ids();
        assert!(roots.contains(&0x1000) && !roots.contains(&0x2000));
        // No class is marked sticky, so the bootstrap loader's classes are roots.
        assert!(roots.contains(&0x100) && !roots.contains(&0x400));
    }

    #[test]
    fn an_unknown_root_is_an_id_only() {
        let mut builder = HprofBuilder::new(4);
        let mut heap = vec![0xFF, 0, 0, 0x10, 0];
        let mut rest = HeapDumpBuilder::new(4);
        rest.add_prim_array_dump_bytes(0x2000, b"x");
        heap.extend(rest.build());
        builder.add_heap_dump(heap);

        let options = ParseOptions {
            keep_unreachable: true,
            ..Default::default()
        };
        let graph = parse_hprof_with_options(&builder.build(), options).unwrap();

        assert_eq!(graph.gc_roots[0].object_id, 0x1000);
        assert!(graph.objects.contains_key(&0x2000));
    }

    #[test]
    fn an_instance_before_its_class_dump_keeps_its_references() {
        let mut builder = HprofBuilder::new(4);
        let mut heap = HeapDumpBuilder::new(4);
        heap.add_gc_root_sticky_class(0x1000)
            .add_instance_dump(0x1000, 0x200, &0x2000u32.to_be_bytes())
            .add_class_dump(0x200, 0x100, 4, &[])
            .add_prim_array_dump_bytes(0x2000, b"x")
            // The field is declared by the superclass, which comes last.
            .add_class_dump(0x100, 0, 4, &[(1, field_types::OBJECT)]);
        builder.add_heap_dump(heap.build());

        let graph = parse_hprof(&builder.build()).unwrap();

        assert_eq!(
            graph
                .objects
                .get(&0x1000)
                .unwrap()
                .references()
                .collect::<Vec<_>>(),
            vec![0x2000]
        );
    }

    #[test]
    fn one_heap_dump_of_a_file_is_read_the_first_by_default() {
        let dump = |id: u64| {
            let mut heap = HeapDumpBuilder::new(4);
            heap.add_gc_root_sticky_class(id)
                .add_prim_array_dump_bytes(id, b"x");
            heap.build()
        };
        let mut records = HprofBuilder::new(4);
        records.add_heap_dump(dump(0x1000));
        records.add_heap_dump(dump(0x2000));
        let mut segments = HprofBuilder::new(4);
        segments.add_heap_dump_segment(dump(0x1000));
        let mut segments = segments.build();
        // HEAP_DUMP_END, then the segment of a second dump.
        segments.extend([TAG_HEAP_DUMP_END, 0, 0, 0, 0, 0, 0, 0, 0]);
        let mut second = HprofBuilder::new(4);
        second.add_heap_dump_segment(dump(0x2000));
        segments.extend(&second.build()[HprofBuilder::new(4).build().len()..]);

        let choose = |number| ParseOptions {
            heap_number: Some(number),
            ..ParseOptions::default()
        };
        for data in [records.build(), segments] {
            for (number, held, other) in [(1, 0x1000, 0x2000), (2, 0x2000, 0x1000)] {
                let graph = parse_hprof_with_options(&data, choose(number)).unwrap();
                assert!(graph.objects.contains_key(&held));
                assert!(!graph.objects.contains_key(&other));
                assert!(graph.heaps.note().is_some());
            }
            assert!(parse_hprof_with_options(&data, choose(3)).is_err());
        }
    }

    /// A later dump of the same file can give a class's address to another.
    #[test]
    fn a_later_dump_does_not_rename_a_class_of_the_heap_read() {
        let dump = |string: u64, name: &str| {
            let mut builder = HprofBuilder::new(4);
            builder.add_string(string, name);
            builder.add_load_class(1, 0x100, 0, string);
            let mut heap = HeapDumpBuilder::new(4);
            heap.add_class_dump(0x100, 0, 0, &[]);
            builder.add_heap_dump(heap.build());
            builder.build()
        };
        let mut data = dump(1, "First");
        data.extend(&dump(2, "Second")[HprofBuilder::new(4).build().len()..]);

        for (number, name) in [(1, "First"), (2, "Second")] {
            let options = ParseOptions {
                heap_number: Some(number),
                ..ParseOptions::default()
            };
            let graph = parse_hprof_with_options(&data, options).unwrap();
            assert_eq!(graph.classes[&0x100].name.as_deref(), Some(name));
        }
    }

    #[test]
    fn locals_of_a_thread_without_an_object_are_roots() {
        let mut builder = HprofBuilder::new(4);
        let mut heap = HeapDumpBuilder::new(4);
        heap.add_gc_root_thread_obj(0, 7, 0)
            .add_gc_root_java_frame(0x2000, 7, 0)
            .add_prim_array_dump_bytes(0x2000, b"x");
        builder.add_heap_dump(heap.build());

        let graph = parse_hprof(&builder.build()).unwrap();

        assert!(graph.root_object_ids().contains(&0x2000));
    }

    #[test]
    fn test_parse_instances() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).unwrap();

        // 0x2001: next=0x2002 (reference), value=42 (int, not a ref)
        let obj1 = graph.objects.get(&0x2001).expect("0x2001 should exist");
        assert_eq!(obj1.class_id, 0x200);
        assert_eq!(obj1.kind, ObjectKind::Instance);
        assert_eq!(obj1.references().collect::<Vec<_>>(), vec![0x2002]);
        assert_eq!(obj1.field_data(), encode_node_instance(0x2002, 42));

        // 0x2002: next=0x2003
        let obj2 = graph.objects.get(&0x2002).expect("0x2002 should exist");
        assert_eq!(obj2.class_id, 0x200);
        assert_eq!(obj2.references().collect::<Vec<_>>(), vec![0x2003]);

        // 0x2003: next=0 (null, filtered out)
        let obj3 = graph.objects.get(&0x2003).expect("0x2003 should exist");
        assert_eq!(obj3.class_id, 0x200);
        assert!(obj3.references().next().is_none());
    }

    #[test]
    fn instance_data_holds_own_fields_before_inherited_ones() {
        use crate::hprof::{read_field, test_fixtures::HeapDumpBuilder, FieldValue};

        let mut heap = HeapDumpBuilder::new(8);
        heap.add_class_dump(0x100, 0, 4, &[(1, field_types::INT)]);
        heap.add_class_dump(0x200, 0x100, 12, &[(2, field_types::OBJECT)]);
        let mut data = 0x2002u64.to_be_bytes().to_vec();
        data.extend_from_slice(&42i32.to_be_bytes());
        heap.add_instance_dump(0x2001, 0x200, &data);
        let mut builder = HprofBuilder::new(8);
        builder
            .add_string(1, "count")
            .add_string(2, "next")
            .add_heap_dump(heap.build());

        let graph = parse_hprof_with_options(
            &builder.build(),
            ParseOptions {
                keep_unreachable: true,
                ..Default::default()
            },
        )
        .expect("parse should succeed");
        let object = &graph.objects.get(&0x2001).unwrap();

        assert_eq!(object.references().collect::<Vec<_>>(), vec![0x2002]);
        assert_eq!(
            read_field(*object, &graph.classes, "next", 8),
            Some(FieldValue::ObjectRef(Some(0x2002)))
        );
        assert_eq!(
            read_field(*object, &graph.classes, "count", 8),
            Some(FieldValue::Int(42))
        );
    }

    #[test]
    fn test_parse_object_array() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).unwrap();

        let arr = graph.objects.get(&0x3000).expect("0x3000 should exist");
        assert_eq!(arr.kind, ObjectKind::ObjectArray { length: 2 });
        assert_eq!(arr.references().collect::<Vec<_>>(), vec![0x2001, 0x2002]);
    }

    #[test]
    fn test_parse_primitive_array() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).unwrap();

        let arr = graph.objects.get(&0x4000).expect("0x4000 should exist");
        assert_eq!(
            arr.kind,
            ObjectKind::PrimitiveArray {
                element_type: field_types::INT,
                length: 3,
            }
        );
        assert!(arr.references().next().is_none());
        assert_eq!(arr.field_data().len(), 12);
    }

    #[test]
    fn test_parse_small_byte_array_is_read_from_the_dump() {
        let mut builder = HprofBuilder::new(8);
        let mut heap = HeapDumpBuilder::new(8);
        heap.add_prim_array_dump_bytes(0x5000, b"hello");
        builder.add_heap_dump(heap.build());

        let graph = parse_hprof_with_options(
            &builder.build(),
            ParseOptions {
                keep_unreachable: true,
                ..Default::default()
            },
        )
        .expect("parse should succeed");
        let array = graph.objects.get(&0x5000).expect("byte array should exist");

        assert_eq!(array.field_data(), b"hello");
    }

    #[test]
    fn test_parse_small_char_array_is_read_from_the_dump() {
        let mut builder = HprofBuilder::new(8);
        let mut heap = HeapDumpBuilder::new(8);
        heap.add_prim_array_dump_chars(0x5002, &[b'H' as u16, b'i' as u16]);
        builder.add_heap_dump(heap.build());

        let graph = parse_hprof_with_options(
            &builder.build(),
            ParseOptions {
                keep_unreachable: true,
                ..Default::default()
            },
        )
        .expect("parse should succeed");
        let array = graph.objects.get(&0x5002).expect("char array should exist");

        assert_eq!(array.field_data(), vec![0, b'H', 0, b'i']);
    }

    #[test]
    fn test_parse_reads_utf16_byte_order_from_string_utf16() {
        for (hi_byte_shift, big_endian) in [(8, true), (0, false)] {
            let mut builder = HprofBuilder::new(8);
            builder.add_string(1, "HI_BYTE_SHIFT");
            let mut heap = HeapDumpBuilder::new(8);
            heap.add_class_dump_with_static_int(0x100, 1, hi_byte_shift);
            builder.add_heap_dump(heap.build());

            let graph = parse_hprof(&builder.build()).expect("parse should succeed");

            assert_eq!(graph.utf16_big_endian, big_endian);
        }
    }

    #[test]
    fn test_parse_stack_frame_and_trace_records() {
        let mut builder = HprofBuilder::new(8);
        builder
            .add_string(1, "com/example/Worker")
            .add_string(2, "run")
            .add_string(3, "()V")
            .add_string(4, "Worker.java")
            .add_load_class(7, 0x200, 0, 1)
            .add_stack_frame(0x9000, 2, 3, 4, 7, 123)
            .add_stack_trace(77, 9, &[0x9000]);

        let graph = parse_hprof(&builder.build()).expect("parse should succeed");

        let frame = graph
            .stack_frames
            .get(&0x9000)
            .expect("stack frame should be parsed");
        assert_eq!(frame.frame_id, 0x9000);
        assert_eq!(frame.method_name, "run");
        assert_eq!(frame.class_name, "com.example.Worker");
        assert_eq!(frame.source_file.as_deref(), Some("Worker.java"));
        assert_eq!(frame.line_number, 123);

        let trace = graph
            .stack_traces
            .get(&77)
            .expect("stack trace should be parsed");
        assert_eq!(trace.serial, 77);
        assert_eq!(trace.thread_serial, 9);
        assert_eq!(trace.frame_ids, vec![0x9000]);
    }

    #[test]
    fn test_parse_gc_roots() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).unwrap();

        let thread_root = graph
            .gc_roots
            .iter()
            .find(|r| r.object_id == 0x1000)
            .expect("should have GC root for 0x1000");

        assert!(matches!(
            thread_root.root_type,
            GcRootType::ThreadObject { .. }
        ));
    }

    #[test]
    fn test_object_count() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).unwrap();
        // 3 INSTANCE_DUMP + 1 OBJ_ARRAY_DUMP + 1 PRIM_ARRAY_DUMP = 5
        assert_eq!(graph.object_count(), 5);
    }

    #[test]
    fn test_class_name_resolution() {
        let data = build_simple_fixture();
        let graph = parse_hprof(&data).unwrap();
        assert_eq!(graph.class_name(0x200), Some("com.example.Node"));
        assert_eq!(graph.class_name(0x100), Some("java.lang.Object"));
    }
}
