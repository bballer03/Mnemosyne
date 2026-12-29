//! The Snapshot API: how features read a parsed heap.
//!
//! A function that takes `&impl Snapshot` cannot touch the parser's structures,
//! so they can change without it. See docs/parity/specs/P1-05-snapshot-api.md.

use crate::graph::UnreachableSet;
use crate::hprof::{
    read_all_fields, read_field, ClassId, ClassInfo, FieldValue, GcRoot, HeapObject, ObjectGraph,
    ObjectId, ObjectKind, StackFrame, StackTrace,
};

/// One object of a snapshot.
#[derive(Clone, Copy)]
pub struct Object<'a>(&'a HeapObject);

impl<'a> Object<'a> {
    pub fn id(self) -> ObjectId {
        self.0.id
    }

    pub fn class_id(self) -> ClassId {
        self.0.class_id
    }

    pub fn shallow_size(self) -> u64 {
        self.0.shallow_size
    }

    pub fn kind(self) -> ObjectKind {
        self.0.kind
    }

    /// Fields or array elements. Not the class: see [`Snapshot::outgoing`].
    pub fn references(self) -> impl Iterator<Item = ObjectId> + 'a {
        self.0.references.iter().copied()
    }

    /// Field values or primitive array content. Empty if it was not retained.
    pub fn field_data(self) -> &'a [u8] {
        &self.0.field_data
    }
}

/// Read access to a parsed heap.
pub trait Snapshot {
    fn identifier_size(&self) -> u8;
    /// Bytes per reference on the dumping JVM's heap.
    fn reference_size(&self) -> u8;
    /// The byte order of UTF-16 text in `byte[]` strings.
    fn utf16_big_endian(&self) -> bool;

    fn object_count(&self) -> usize;
    fn total_shallow_size(&self) -> u64;
    /// Every object, in no particular order.
    fn objects(&self) -> impl Iterator<Item = Object<'_>>;
    fn object(&self, id: ObjectId) -> Option<Object<'_>>;

    fn class_count(&self) -> usize;
    /// Every class, in no particular order.
    fn classes(&self) -> impl Iterator<Item = &ClassInfo>;
    fn class(&self, class_id: ClassId) -> Option<&ClassInfo>;
    fn class_name(&self, class_id: ClassId) -> Option<&str>;

    /// Everything `object` keeps alive: its class first, then its references.
    fn outgoing<'a>(&'a self, object: Object<'a>) -> impl Iterator<Item = ObjectId> + 'a;
    /// The objects whose fields or elements hold `id`. Scans every object.
    fn referrers(&self, id: ObjectId) -> Vec<ObjectId>;
    /// The value of one instance field, `None` if it cannot be read.
    fn field(&self, object: Object<'_>, name: &str) -> Option<FieldValue>;
    /// All instance fields that can be read.
    fn fields(&self, object: Object<'_>) -> Vec<(String, FieldValue)>;

    /// Every GC root record of the dump.
    fn gc_roots(&self) -> &[GcRoot];
    /// The records behind [`Self::root_object_ids`].
    fn root_records(&self) -> impl Iterator<Item = &GcRoot>;
    /// The objects reachability starts from.
    fn root_object_ids(&self) -> impl Iterator<Item = ObjectId>;

    fn stack_trace(&self, serial: u32) -> Option<&StackTrace>;
    fn stack_frame(&self, frame_id: ObjectId) -> Option<&StackFrame>;

    /// The objects no GC root led to.
    fn unreachable(&self) -> &UnreachableSet;
}

impl Snapshot for ObjectGraph {
    fn identifier_size(&self) -> u8 {
        self.identifier_size
    }

    fn reference_size(&self) -> u8 {
        self.reference_size
    }

    fn utf16_big_endian(&self) -> bool {
        self.utf16_big_endian
    }

    fn object_count(&self) -> usize {
        self.objects.len()
    }

    fn total_shallow_size(&self) -> u64 {
        ObjectGraph::total_shallow_size(self)
    }

    fn objects(&self) -> impl Iterator<Item = Object<'_>> {
        self.objects.values().map(Object)
    }

    fn object(&self, id: ObjectId) -> Option<Object<'_>> {
        self.objects.get(&id).map(Object)
    }

    fn class_count(&self) -> usize {
        self.classes.len()
    }

    fn classes(&self) -> impl Iterator<Item = &ClassInfo> {
        self.classes.values()
    }

    fn class(&self, class_id: ClassId) -> Option<&ClassInfo> {
        self.classes.get(&class_id)
    }

    fn class_name(&self, class_id: ClassId) -> Option<&str> {
        ObjectGraph::class_name(self, class_id)
    }

    fn outgoing<'a>(&'a self, object: Object<'a>) -> impl Iterator<Item = ObjectId> + 'a {
        ObjectGraph::outgoing(self, object.0)
    }

    fn referrers(&self, id: ObjectId) -> Vec<ObjectId> {
        ObjectGraph::referrers(self, id)
    }

    fn field(&self, object: Object<'_>, name: &str) -> Option<FieldValue> {
        read_field(object.0, &self.classes, name, self.identifier_size)
    }

    fn fields(&self, object: Object<'_>) -> Vec<(String, FieldValue)> {
        read_all_fields(object.0, &self.classes, self.identifier_size)
    }

    fn gc_roots(&self) -> &[GcRoot] {
        &self.gc_roots
    }

    fn root_records(&self) -> impl Iterator<Item = &GcRoot> {
        ObjectGraph::root_records(self)
    }

    fn root_object_ids(&self) -> impl Iterator<Item = ObjectId> {
        ObjectGraph::root_object_ids(self).into_iter()
    }

    fn stack_trace(&self, serial: u32) -> Option<&StackTrace> {
        self.stack_traces.get(&serial)
    }

    fn stack_frame(&self, frame_id: ObjectId) -> Option<&StackFrame> {
        self.stack_frames.get(&frame_id)
    }

    fn unreachable(&self) -> &UnreachableSet {
        &self.unreachable
    }
}
