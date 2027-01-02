use super::{Heaps, Object, ObjectTable};
use crate::graph::UnreachableSet;
use byteorder::{BigEndian, ReadBytesExt};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;

/// Unique identifier for a heap object (HPROF object ID).
/// Using u64 to support both 4-byte and 8-byte identifier sizes.
pub type ObjectId = u64;

/// Unique identifier for a class (the object ID of the java.lang.Class instance).
pub type ClassId = u64;

/// The complete object graph parsed from an HPROF dump.
/// This is the central data structure that the dominator tree,
/// retained size computation, and all graph-backed analysis depend on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectGraph {
    /// All heap objects, found by their object ID.
    pub(crate) objects: ObjectTable,

    /// Class metadata indexed by class object ID.
    pub(crate) classes: HashMap<ClassId, ClassInfo>,

    /// GC root entries — objects directly reachable from the VM root set.
    pub(crate) gc_roots: Vec<GcRoot>,

    /// String table: HPROF string ID → string value.
    /// Used to resolve class names, field names, etc.
    pub(crate) strings: HashMap<u64, String>,

    /// Each class's static fields, in the order of the dump, which is also the
    /// order of [`ClassInfo::static_references`].
    #[serde(default)]
    pub(crate) statics: HashMap<ClassId, Vec<(String, FieldValue)>>,

    /// LOAD_CLASS entries: class serial → (class_obj_id, name_string_id).
    pub(crate) loaded_classes: HashMap<u32, LoadedClass>,

    /// Parsed STACK_TRACE records keyed by trace serial.
    pub(crate) stack_traces: HashMap<u32, StackTrace>,

    /// Parsed STACK_FRAME records keyed by frame ID.
    pub(crate) stack_frames: HashMap<ObjectId, StackFrame>,

    /// The objects no GC root led to. They are gone from `objects` unless the
    /// parse was asked to keep them.
    pub(crate) unreachable: UnreachableSet,

    /// The heaps of the file, and which one this graph is.
    #[serde(default)]
    pub(crate) heaps: Heaps,

    /// When the dump was written, from the HPROF header: milliseconds since
    /// 1970, or 0 where the file does not say.
    #[serde(default)]
    pub(crate) taken_millis: u64,

    /// The identifier size from the HPROF header (4 or 8 bytes).
    pub(crate) identifier_size: u8,

    /// Bytes per reference on the dumping JVM's heap: the identifier size, or 4
    /// under compressed oops.
    pub(crate) reference_size: u8,

    /// The byte order of UTF-16 text in `byte[]` strings. It is the dumping
    /// machine's, so little-endian unless the dump says otherwise. `char[]`
    /// elements are always big-endian, like the rest of the file.
    pub(crate) utf16_big_endian: bool,
}

/// A heap object to put into a graph built by hand in a test. The graph itself
/// holds objects as arrays; read them as [`Object`].
#[cfg(any(test, feature = "test-fixtures"))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeapObject {
    /// The object's unique ID in the heap.
    pub id: ObjectId,

    /// The class of this object.
    pub class_id: ClassId,

    /// Shallow size in bytes (instance size for instances,
    /// header + element data for arrays).
    pub shallow_size: u64,

    /// Object IDs referenced by this object's fields or array elements.
    /// For INSTANCE_DUMP: reference-type field values.
    /// For OBJ_ARRAY_DUMP: array elements.
    /// For PRIM_ARRAY_DUMP: empty (no outgoing references).
    pub references: Vec<ObjectId>,

    /// Raw instance field data from INSTANCE_DUMP, or primitive array content
    /// for PRIM_ARRAY_DUMP. Empty if field data was not retained.
    pub field_data: Vec<u8>,

    /// What kind of object this is.
    pub kind: ObjectKind,
}

/// Parsed STACK_TRACE record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StackTrace {
    pub serial: u32,
    pub thread_serial: u32,
    pub frame_ids: Vec<ObjectId>,
}

/// Parsed STACK_FRAME record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StackFrame {
    pub frame_id: ObjectId,
    pub method_name: String,
    /// As the dump writes it, such as `(J)V`.
    pub signature: String,
    pub class_name: String,
    pub source_file: Option<String>,
    pub line_number: i32,
}

/// Discriminant for the type of heap object.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ObjectKind {
    /// A class instance (INSTANCE_DUMP).
    Instance,
    /// An object array (OBJ_ARRAY_DUMP).
    ObjectArray {
        /// Number of elements in the array.
        length: u32,
    },
    /// A primitive array (PRIM_ARRAY_DUMP).
    PrimitiveArray {
        /// The element type (4=bool, 5=char, 6=float, 7=double, 8=byte, 9=short, 10=int, 11=long).
        element_type: u8,
        /// Number of elements.
        length: u32,
    },
}

/// Metadata about a Java class, parsed from CLASS_DUMP sub-records.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassInfo {
    /// The object ID of this class's java.lang.Class instance.
    pub class_obj_id: ClassId,

    /// The superclass object ID (0 if java.lang.Object).
    pub super_class_id: ClassId,

    /// The classloader object ID (0 if bootstrap loader).
    pub class_loader_id: ObjectId,

    /// Size of an instance of this class in bytes (from CLASS_DUMP).
    pub instance_size: u32,

    /// Fully-qualified class name (resolved from string table).
    /// None if the string table entry was not found.
    pub name: Option<String>,

    /// Instance field descriptors in declaration order.
    /// The parser needs these to correctly read INSTANCE_DUMP field values
    /// and identify which fields are reference types.
    pub instance_fields: Vec<FieldDescriptor>,

    /// Static field values that are references (for GC root tracing).
    pub static_references: Vec<ObjectId>,
}

/// Descriptor for a single instance field of a class.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldDescriptor {
    /// Field name (resolved from string table, or None).
    pub name: Option<String>,

    /// Field type tag from HPROF (2=object, 4=bool, 5=char, etc.).
    pub field_type: u8,
}

/// A GC root entry — an object directly reachable from the VM.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcRoot {
    /// The rooted object ID.
    pub object_id: ObjectId,

    /// What kind of GC root this is.
    pub root_type: GcRootType,
}

/// Types of GC roots from the HPROF spec.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum GcRootType {
    JniGlobal,
    JniLocal {
        thread_serial: u32,
        frame: u32,
    },
    JavaFrame {
        thread_serial: u32,
        frame: u32,
    },
    NativeStack {
        thread_serial: u32,
    },
    StickyClass,
    ThreadBlock {
        thread_serial: u32,
    },
    MonitorUsed,
    ThreadObject {
        thread_serial: u32,
        stack_trace_serial: u32,
    },
    /// Not in the dump: added so that kept unreachable objects are reachable.
    Unreachable,
    /// Catch-all for root types we don't specifically handle.
    Unknown(u8),
}

impl GcRootType {
    /// The serial of the thread whose stack or locals hold this root.
    pub fn thread_context(&self) -> Option<u32> {
        match *self {
            Self::JniLocal { thread_serial, .. }
            | Self::JavaFrame { thread_serial, .. }
            | Self::NativeStack { thread_serial }
            | Self::ThreadBlock { thread_serial } => Some(thread_serial),
            _ => None,
        }
    }
}

/// LOAD_CLASS record data.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedClass {
    /// Class serial number.
    pub serial: u32,
    /// Object ID of the java.lang.Class instance.
    pub class_obj_id: ClassId,
    /// String ID of the class name.
    pub name_string_id: u64,
}

/// HPROF field type constants.
pub mod field_types {
    pub const OBJECT: u8 = 2;
    pub const BOOLEAN: u8 = 4;
    pub const CHAR: u8 = 5;
    pub const FLOAT: u8 = 6;
    pub const DOUBLE: u8 = 7;
    pub const BYTE: u8 = 8;
    pub const SHORT: u8 = 9;
    pub const INT: u8 = 10;
    pub const LONG: u8 = 11;
}

/// A float is written as its bits: JSON has no NaN or infinity.
mod f32_bits {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &f32, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(value.to_bits())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f32, D::Error> {
        u32::deserialize(deserializer).map(f32::from_bits)
    }
}

/// As [`f32_bits`].
mod f64_bits {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(value.to_bits())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        u64::deserialize(deserializer).map(f64::from_bits)
    }
}

/// Typed representation of a single field value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FieldValue {
    Boolean(bool),
    Byte(i8),
    Char(u16),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(#[serde(with = "f32_bits")] f32),
    Double(#[serde(with = "f64_bits")] f64),
    ObjectRef(Option<ObjectId>),
}

/// Returns the size in bytes of a value of the given HPROF field type.
/// For object references, returns the identifier_size.
pub fn field_value_size(field_type: u8, identifier_size: u8) -> Option<u8> {
    match field_type {
        field_types::OBJECT => Some(identifier_size),
        field_types::BOOLEAN | field_types::BYTE => Some(1),
        field_types::CHAR | field_types::SHORT => Some(2),
        field_types::FLOAT | field_types::INT => Some(4),
        field_types::DOUBLE | field_types::LONG => Some(8),
        _ => None,
    }
}

/// Read a single named field from an object's field data.
/// Returns None if the field is not found or field_data is empty.
pub fn read_field(
    object: Object<'_>,
    classes: &HashMap<ClassId, ClassInfo>,
    field_name: &str,
    id_size: u8,
) -> Option<FieldValue> {
    let data = object.field_data();
    if data.is_empty() {
        return None;
    }

    let mut offset = 0usize;
    for descriptor in class_field_layout(classes, object.class_id) {
        let width = usize::from(field_value_size(descriptor.field_type, id_size)?);
        if offset + width > data.len() {
            return None;
        }

        if descriptor.name.as_deref() == Some(field_name) {
            return read_field_value(
                &data[offset..offset + width],
                descriptor.field_type,
                id_size,
            );
        }

        offset += width;
    }

    None
}

/// Read all fields of an object.
pub fn read_all_fields(
    object: Object<'_>,
    classes: &HashMap<ClassId, ClassInfo>,
    id_size: u8,
) -> Vec<(String, FieldValue)> {
    let data = object.field_data();
    if data.is_empty() {
        return Vec::new();
    }

    let mut fields = Vec::new();
    let mut offset = 0usize;

    for (index, descriptor) in class_field_layout(classes, object.class_id)
        .into_iter()
        .enumerate()
    {
        let Some(width) = field_value_size(descriptor.field_type, id_size).map(usize::from) else {
            break;
        };
        if offset + width > data.len() {
            break;
        }

        if let Some(value) = read_field_value(
            &data[offset..offset + width],
            descriptor.field_type,
            id_size,
        ) {
            let name = descriptor
                .name
                .unwrap_or_else(|| format!("<unnamed_field_{index}>"));
            fields.push((name, value));
        }

        offset += width;
    }

    fields
}

fn class_field_layout(
    classes: &HashMap<ClassId, ClassInfo>,
    class_id: ClassId,
) -> Vec<FieldDescriptor> {
    fn collect(
        classes: &HashMap<ClassId, ClassInfo>,
        class_id: ClassId,
        fields: &mut Vec<FieldDescriptor>,
    ) {
        if class_id == 0 {
            return;
        }

        let Some(class_info) = classes.get(&class_id) else {
            return;
        };

        fields.extend(class_info.instance_fields.iter().cloned());
        collect(classes, class_info.super_class_id, fields);
    }

    let mut fields = Vec::new();
    collect(classes, class_id, &mut fields);
    fields
}

pub(crate) fn read_field_value(bytes: &[u8], field_type: u8, id_size: u8) -> Option<FieldValue> {
    let mut cursor = Cursor::new(bytes);
    match field_type {
        field_types::BOOLEAN => Some(FieldValue::Boolean(bytes.first().copied()? != 0)),
        field_types::BYTE => Some(FieldValue::Byte(bytes.first().copied()? as i8)),
        field_types::CHAR => Some(FieldValue::Char(cursor.read_u16::<BigEndian>().ok()?)),
        field_types::SHORT => Some(FieldValue::Short(cursor.read_i16::<BigEndian>().ok()?)),
        field_types::INT => Some(FieldValue::Int(cursor.read_i32::<BigEndian>().ok()?)),
        field_types::LONG => Some(FieldValue::Long(cursor.read_i64::<BigEndian>().ok()?)),
        field_types::FLOAT => Some(FieldValue::Float(cursor.read_f32::<BigEndian>().ok()?)),
        field_types::DOUBLE => Some(FieldValue::Double(cursor.read_f64::<BigEndian>().ok()?)),
        field_types::OBJECT => {
            let id = match id_size {
                4 => u64::from(cursor.read_u32::<BigEndian>().ok()?),
                8 => cursor.read_u64::<BigEndian>().ok()?,
                _ => return None,
            };
            Some(FieldValue::ObjectRef((id != 0).then_some(id)))
        }
        _ => None,
    }
}

impl ObjectGraph {
    /// Create an empty object graph.
    pub fn new(identifier_size: u8) -> Self {
        Self {
            objects: ObjectTable::default(),
            classes: HashMap::new(),
            gc_roots: Vec::new(),
            strings: HashMap::new(),
            statics: HashMap::new(),
            loaded_classes: HashMap::new(),
            stack_traces: HashMap::new(),
            stack_frames: HashMap::new(),
            unreachable: UnreachableSet::default(),
            identifier_size,
            reference_size: identifier_size,
            heaps: Heaps::default(),
            taken_millis: 0,
            utf16_big_endian: false,
        }
    }

    /// Add an object, to build a graph by hand in a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn insert_object(&mut self, object: HeapObject) {
        self.objects.insert(object.id, object);
    }

    /// Add a class, to build a graph by hand in a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn insert_class(&mut self, class: ClassInfo) {
        self.classes.insert(class.class_obj_id, class);
    }

    /// A copy of an object, to change in a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn copy_object(&self, id: ObjectId) -> HeapObject {
        let object = self.objects.get(&id).expect("an object to copy");
        HeapObject {
            id,
            class_id: object.class_id,
            shallow_size: object.shallow_size,
            references: object.references().collect(),
            field_data: object.field_data().to_vec(),
            kind: object.kind,
        }
    }

    /// Change an object, in a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn change_object(&mut self, id: ObjectId, change: impl FnOnce(&mut HeapObject)) {
        let mut object = self.copy_object(id);
        change(&mut object);
        self.objects.insert(id, object);
    }

    /// Add a stack trace, in a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn insert_stack_trace(&mut self, trace: StackTrace) {
        self.stack_traces.insert(trace.serial, trace);
    }

    /// Add a stack frame, in a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn insert_stack_frame(&mut self, frame: StackFrame) {
        self.stack_frames.insert(frame.frame_id, frame);
    }

    /// Add a GC root record, to build a graph by hand in a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn insert_gc_root(&mut self, root: GcRoot) {
        self.gc_roots.push(root);
    }

    /// Resolve the fully-qualified class name for a given class ID.
    pub(crate) fn class_name(&self, class_id: ClassId) -> Option<&str> {
        self.classes.get(&class_id)?.name.as_deref()
    }

    /// Everything that keeps alive from `object`: its class, then its fields,
    /// elements or (for a class object) superclass, loader and statics.
    pub(crate) fn outgoing<'a>(&self, object: Object<'a>) -> impl Iterator<Item = ObjectId> + 'a {
        // Class id 0 means unknown; object 0 is the system class loader.
        (object.class_id != 0)
            .then_some(object.class_id)
            .into_iter()
            .chain(object.references())
    }

    /// [`Self::outgoing`] by object number, without the references that have
    /// no object.
    pub(crate) fn outgoing_numbers(&self, number: u32) -> impl Iterator<Item = u32> + '_ {
        self.objects
            .class_object(number as usize)
            .into_iter()
            .chain(self.objects.target_numbers(number as usize))
    }

    pub(crate) fn incoming_numbers(&self, number: u32) -> impl Iterator<Item = u32> + '_ {
        self.objects.inbound(number as usize).iter().copied()
    }

    pub(crate) fn shallow_size(&self, number: u32) -> u64 {
        self.objects.shallow_size(number as usize)
    }

    /// The `at`-th place of [`Self::outgoing_numbers`], counting those that
    /// have no object: `None` past the last one. The first is the class.
    pub(crate) fn outgoing_slot(&self, number: u32, at: u32) -> Option<Option<u32>> {
        match at.checked_sub(1) {
            None => Some(self.objects.class_object(number as usize)),
            Some(reference) => self.objects.target(number as usize, reference as usize),
        }
    }

    /// The roots that reachability starts from. A thread's locals and stack
    /// entries are not among them: the thread object references them, so it
    /// dominates them. `gc_roots` still lists every record of the dump.
    pub(crate) fn root_object_ids(&self) -> HashSet<ObjectId> {
        self.root_records().map(|root| root.object_id).collect()
    }

    /// The records behind [`Self::root_object_ids`].
    pub(crate) fn root_records(&self) -> impl Iterator<Item = &GcRoot> + '_ {
        let threads: HashSet<u32> = self.threads().map(|(serial, _)| serial).collect();
        self.gc_roots.iter().filter(move |root| {
            root.root_type
                .thread_context()
                .is_none_or(|serial| !threads.contains(&serial))
                && self.objects.contains_key(&root.object_id)
        })
    }

    /// (thread serial, thread object) for each thread object in the dump. The
    /// HPROF agent also writes threads without an object, with id 0: their
    /// locals are roots on their own.
    pub(crate) fn threads(&self) -> impl Iterator<Item = (u32, ObjectId)> + '_ {
        self.gc_roots
            .iter()
            .filter_map(|root| match root.root_type {
                GcRootType::ThreadObject { thread_serial, .. }
                    if root.object_id != 0 && self.objects.contains_key(&root.object_id) =>
                {
                    Some((thread_serial, root.object_id))
                }
                _ => None,
            })
    }

    /// The elements of the object array with this number, null as `None`.
    /// Empty for anything else, and if the dump cannot be read.
    pub(crate) fn elements(&self, number: u32) -> impl Iterator<Item = Option<ObjectId>> + '_ {
        let width = usize::from(self.identifier_size).clamp(1, 8);
        let bytes = self.objects.element_bytes(number as usize, width);
        bytes.chunks_exact(width).map(|element| {
            let id = element.iter().fold(0, |id, &b| id << 8 | u64::from(b));
            (id != 0).then_some(id)
        })
    }

    /// `class`'s static fields.
    pub(crate) fn statics(&self, class: ClassId) -> &[(String, FieldValue)] {
        self.statics.get(&class).map_or(&[], Vec::as_slice)
    }

    /// The element at `at` of the object array with this number, null as
    /// `None`; `None` outside it.
    pub(crate) fn element(&self, number: u32, at: usize) -> Option<Option<ObjectId>> {
        let width = usize::from(self.identifier_size).clamp(1, 8);
        let bytes = self.objects.element_bytes(number as usize, width);
        let element = bytes.chunks_exact(width).nth(at)?;
        let id = element.iter().fold(0, |id, &b| id << 8 | u64::from(b));
        Some((id != 0).then_some(id))
    }

    /// The objects `id` references, its class first, each once: MAT's outbound
    /// references. Null fields and references to missing objects are left out.
    pub(crate) fn outbounds(&self, id: ObjectId) -> Vec<ObjectId> {
        self.objects.number_of(id).map_or_else(Vec::new, |number| {
            let numbers = self.objects.outbound(number).into_iter();
            numbers.map(|to| self.objects.ids()[to as usize]).collect()
        })
    }

    /// The objects that reference `id`, each once, in address order: MAT's
    /// inbound references. A class object's include its instances.
    pub(crate) fn inbounds(&self, id: ObjectId) -> Vec<ObjectId> {
        self.objects.number_of(id).map_or_else(Vec::new, |number| {
            let numbers = self.objects.inbound(number).iter();
            numbers
                .map(|&from| self.objects.ids()[from as usize])
                .collect()
        })
    }

    /// Returns the total number of objects in the graph.
    pub(crate) fn object_count(&self) -> usize {
        self.objects.len()
    }

    /// Returns the total shallow size of all objects.
    pub(crate) fn total_shallow_size(&self) -> u64 {
        // The sizes only: an object built whole reads every column.
        (0..self.objects.len())
            .map(|number| self.objects.shallow_size(number))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add_class(
        graph: &mut ObjectGraph,
        class_obj_id: ClassId,
        super_class_id: ClassId,
        fields: Vec<FieldDescriptor>,
    ) {
        graph.classes.insert(
            class_obj_id,
            ClassInfo {
                class_obj_id,
                super_class_id,
                class_loader_id: 0,
                instance_size: 0,
                name: Some(format!("Class{class_obj_id}")),
                instance_fields: fields,
                static_references: Vec::new(),
            },
        );
    }

    fn encode_test_field_data() -> Vec<u8> {
        // HPROF order: the class's own fields, then the inherited ones.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0x99u64.to_be_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&42i32.to_be_bytes());
        bytes
    }

    #[test]
    fn read_field_walks_inherited_layout() {
        let mut graph = ObjectGraph::new(8);
        add_class(
            &mut graph,
            100,
            0,
            vec![FieldDescriptor {
                name: Some("count".into()),
                field_type: field_types::INT,
            }],
        );
        add_class(
            &mut graph,
            200,
            100,
            vec![
                FieldDescriptor {
                    name: Some("next".into()),
                    field_type: field_types::OBJECT,
                },
                FieldDescriptor {
                    name: Some("active".into()),
                    field_type: field_types::BOOLEAN,
                },
            ],
        );

        let object = HeapObject {
            id: 1,
            class_id: 200,
            shallow_size: 0,
            references: vec![0x99],
            field_data: encode_test_field_data(),
            kind: ObjectKind::Instance,
        };

        assert_eq!(
            read_field(Object::from(&object), &graph.classes, "count", 8),
            Some(FieldValue::Int(42))
        );
        assert_eq!(
            read_field(Object::from(&object), &graph.classes, "next", 8),
            Some(FieldValue::ObjectRef(Some(0x99)))
        );
        assert_eq!(
            read_field(Object::from(&object), &graph.classes, "active", 8),
            Some(FieldValue::Boolean(true))
        );
        assert_eq!(
            read_field(Object::from(&object), &graph.classes, "missing", 8),
            None
        );
    }

    #[test]
    fn read_all_fields_returns_declared_order() {
        let mut graph = ObjectGraph::new(8);
        add_class(
            &mut graph,
            100,
            0,
            vec![FieldDescriptor {
                name: Some("count".into()),
                field_type: field_types::INT,
            }],
        );
        add_class(
            &mut graph,
            200,
            100,
            vec![
                FieldDescriptor {
                    name: Some("next".into()),
                    field_type: field_types::OBJECT,
                },
                FieldDescriptor {
                    name: Some("active".into()),
                    field_type: field_types::BOOLEAN,
                },
            ],
        );

        let object = HeapObject {
            id: 1,
            class_id: 200,
            shallow_size: 0,
            references: vec![0x99],
            field_data: encode_test_field_data(),
            kind: ObjectKind::Instance,
        };

        let fields = read_all_fields(Object::from(&object), &graph.classes, 8);
        assert_eq!(fields.len(), 3);
        assert_eq!(
            fields[0],
            ("next".into(), FieldValue::ObjectRef(Some(0x99)))
        );
        assert_eq!(fields[1], ("active".into(), FieldValue::Boolean(true)));
        assert_eq!(fields[2], ("count".into(), FieldValue::Int(42)));
    }
}
