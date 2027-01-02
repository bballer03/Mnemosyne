//! The Snapshot API: how features read a parsed heap.
//!
//! A function that takes `&impl Snapshot` cannot touch the parser's structures,
//! so they can change without it. See docs/parity/specs/P1-05-snapshot-api.md.

use crate::graph::UnreachableSet;
pub use crate::hprof::Object;
use crate::hprof::{
    read_all_fields, read_field, ClassId, ClassInfo, FieldValue, GcRoot, Heaps, ObjectGraph,
    ObjectId, StackFrame, StackTrace,
};
use crate::snapshot::column::Column;

/// The addresses of a snapshot's objects, as [`Snapshot::object_ids`] gives them.
#[derive(Debug, Clone, Default)]
pub struct ObjectIds(pub(crate) Column<ObjectId>);

/// Read access to a parsed heap.
pub trait Snapshot: Sync {
    fn identifier_size(&self) -> u8;
    /// Bytes per reference on the dumping JVM's heap.
    fn reference_size(&self) -> u8;
    /// Which heap of the file this is, if the file holds several.
    fn heap_note(&self) -> Option<String>;
    /// The heaps of the file, if it holds more than one.
    fn heaps(&self) -> Option<&Heaps>;
    /// When this heap was written, in milliseconds since 1970, if the file says.
    fn taken_millis(&self) -> Option<u64>;
    /// The byte order of UTF-16 text in `byte[]` strings.
    fn utf16_big_endian(&self) -> bool;

    fn object_count(&self) -> usize;
    fn total_shallow_size(&self) -> u64;
    /// Every object, in address order.
    fn objects(&self) -> impl Iterator<Item = Object<'_>>;
    fn object(&self, id: ObjectId) -> Option<Object<'_>>;

    fn class_count(&self) -> usize;
    /// Every class, in no particular order.
    fn classes(&self) -> impl Iterator<Item = &ClassInfo>;
    fn class(&self, class_id: ClassId) -> Option<&ClassInfo>;
    fn class_name(&self, class_id: ClassId) -> Option<&str>;

    /// Everything `object` keeps alive: its class first, then its references.
    fn outgoing<'a>(&'a self, object: Object<'a>) -> impl Iterator<Item = ObjectId> + 'a;
    /// An object's number: its place in [`Self::objects`].
    fn number_of(&self, id: ObjectId) -> Option<u32>;
    /// [`Self::outgoing`] of the object with this number, as numbers. Leaves
    /// out references to addresses that have no object.
    fn outgoing_numbers(&self, number: u32) -> impl Iterator<Item = u32> + '_;
    /// The numbers of the objects that reference the one with this number,
    /// each once.
    fn incoming_numbers(&self, number: u32) -> impl Iterator<Item = u32> + '_;
    /// The `at`-th of [`Self::outgoing_numbers`], to stop and resume a walk
    /// without a copy of the references. Places without an object count:
    /// `None` is past the last one, `Some(None)` one to pass over.
    fn outgoing_slot(&self, number: u32, at: u32) -> Option<Option<u32>>;

    /// The shallow size of the object with this number, without looking it up
    /// by address. `number` is below [`Self::object_ids`]' length.
    fn shallow_size(&self, number: u32) -> u64;
    /// The class of the object with this number, read like [`Self::shallow_size`]:
    /// a walk of all objects that needs no more reads no other column.
    fn class_of(&self, number: u32) -> ClassId;
    /// How many references [`Object::references`] gives over all objects.
    fn reference_count(&self) -> usize;
    /// Every object's address, ascending. Shares the snapshot's array if it can.
    fn object_ids(&self) -> ObjectIds;
    /// What `id` references, its class first, each once. References to
    /// addresses that have no object are left out.
    fn outbounds(&self, id: ObjectId) -> Vec<ObjectId>;
    /// [`Self::inbounds`] by object number, without a copy.
    fn inbound_numbers(&self, number: u32) -> &[u32];
    /// The objects that reference `id`, each once, in address order.
    fn inbounds(&self, id: ObjectId) -> Vec<ObjectId>;
    /// Whether the dump can still be read. Field values and array contents are
    /// read from it; without it they come back empty.
    fn values_available(&self) -> bool;
    /// The value of one instance field, `None` if it cannot be read.
    fn field(&self, object: Object<'_>, name: &str) -> Option<FieldValue>;
    /// All instance fields that can be read.
    fn fields(&self, object: Object<'_>) -> Vec<(String, FieldValue)>;

    /// The elements of the object array with this number, null as `None`.
    /// Empty for anything else, and if the dump cannot be read.
    fn elements(&self, number: u32) -> impl Iterator<Item = Option<ObjectId>> + '_;
    /// The static fields of `class`, in the order of the dump.
    fn statics(&self, class_id: ClassId) -> &[(String, FieldValue)];
    /// The `at`-th of [`Self::elements`], found without reading those before
    /// it; `None` past the last one.
    fn element(&self, number: u32, at: usize) -> Option<Option<ObjectId>>;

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

    fn taken_millis(&self) -> Option<u64> {
        (self.taken_millis > 0).then(|| self.taken_millis + self.heaps.offset_millis())
    }

    fn heap_note(&self) -> Option<String> {
        self.heaps.note()
    }

    fn heaps(&self) -> Option<&Heaps> {
        self.heaps.several()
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
        self.objects.values()
    }

    fn object(&self, id: ObjectId) -> Option<Object<'_>> {
        self.objects.get(&id)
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
        ObjectGraph::outgoing(self, object)
    }

    fn number_of(&self, id: ObjectId) -> Option<u32> {
        self.objects.number_of(id).map(|number| number as u32)
    }

    fn outgoing_numbers(&self, number: u32) -> impl Iterator<Item = u32> + '_ {
        ObjectGraph::outgoing_numbers(self, number)
    }

    fn incoming_numbers(&self, number: u32) -> impl Iterator<Item = u32> + '_ {
        ObjectGraph::incoming_numbers(self, number)
    }

    fn outgoing_slot(&self, number: u32, at: u32) -> Option<Option<u32>> {
        ObjectGraph::outgoing_slot(self, number, at)
    }

    fn shallow_size(&self, number: u32) -> u64 {
        ObjectGraph::shallow_size(self, number)
    }

    fn class_of(&self, number: u32) -> ClassId {
        self.objects.class_id(number as usize)
    }

    fn reference_count(&self) -> usize {
        self.objects.total_references()
    }

    fn object_ids(&self) -> ObjectIds {
        ObjectIds(self.objects.id_column())
    }

    fn outbounds(&self, id: ObjectId) -> Vec<ObjectId> {
        ObjectGraph::outbounds(self, id)
    }

    fn inbound_numbers(&self, number: u32) -> &[u32] {
        self.objects.inbound(number as usize)
    }

    fn inbounds(&self, id: ObjectId) -> Vec<ObjectId> {
        ObjectGraph::inbounds(self, id)
    }

    fn values_available(&self) -> bool {
        self.objects.values_available()
    }

    fn field(&self, object: Object<'_>, name: &str) -> Option<FieldValue> {
        read_field(object, &self.classes, name, self.identifier_size)
    }

    fn fields(&self, object: Object<'_>) -> Vec<(String, FieldValue)> {
        read_all_fields(object, &self.classes, self.identifier_size)
    }

    fn elements(&self, number: u32) -> impl Iterator<Item = Option<ObjectId>> + '_ {
        ObjectGraph::elements(self, number)
    }

    fn statics(&self, class_id: ClassId) -> &[(String, FieldValue)] {
        ObjectGraph::statics(self, class_id)
    }

    fn element(&self, number: u32, at: usize) -> Option<Option<ObjectId>> {
        ObjectGraph::element(self, number, at)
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
