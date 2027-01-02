//! What an object is called by what it holds: the text of a string, the value
//! of a boxed number, the name of a thread or an enum constant. The rules are
//! those seen in MAT's answers (docs/parity/specs/P4-11-12-maps.md).

use crate::analysis::string_analysis::{char_array_text, extract_string_value, TEXT_CLASSES};
use crate::hprof::{field_types, FieldValue, ObjectId, ObjectKind};
use crate::snapshot::Snapshot;

use super::inspect::decimal;
use super::names_jdk;
use super::synth::truncate_string;

/// MAT reads no more of an array's start than this.
const SHOWN: usize = 1024;

/// The fields of the object at `id`, its own class's first.
pub(super) struct Fields<'a, S> {
    pub(super) snapshot: &'a S,
    all: Vec<(String, FieldValue)>,
}

impl<S: Snapshot> Fields<'_, S> {
    /// The field as its topmost declaring class has it: a subclass may name a
    /// field of its own the same.
    pub(super) fn get(&self, name: &str) -> Option<&FieldValue> {
        let (_, value) = self.all.iter().rev().find(|(field, _)| field == name)?;
        Some(value)
    }

    pub(super) fn reference(&self, name: &str) -> Option<ObjectId> {
        match self.get(name)? {
            FieldValue::ObjectRef(to) => *to,
            _ => None,
        }
    }

    /// The text of the string or `char[]` in a field.
    pub(super) fn text(&self, name: &str) -> Option<String> {
        let id = self.reference(name)?;
        extract_string_value(self.snapshot, id).or_else(|| char_array_text(self.snapshot, id))
    }

    pub(super) fn long(&self, name: &str) -> Option<i64> {
        match *self.get(name)? {
            FieldValue::Int(value) => Some(i64::from(value)),
            FieldValue::Long(value) => Some(value),
            _ => None,
        }
    }
}

pub(super) fn fields<S: Snapshot>(snapshot: &S, id: ObjectId) -> Option<Fields<'_, S>> {
    let all = snapshot.fields(snapshot.object(id)?);
    Some(Fields { snapshot, all })
}

/// [`object_name`] as every table shows it: a long one is cut.
pub(super) fn shown_name(snapshot: &impl Snapshot, id: ObjectId) -> Option<String> {
    object_name(snapshot, id).map(truncate_string)
}

/// The name of the object at `id`, if its class is one that has names.
pub(super) fn object_name(snapshot: &impl Snapshot, id: ObjectId) -> Option<String> {
    // A class object is called by its class.
    if snapshot.class(id).is_some() {
        return None;
    }
    let object = snapshot.object(id)?;
    let mut class_id = object.class_id();
    // A damaged dump can name a class as its own ancestor.
    for _ in 0..1000 {
        let at = snapshot.class(class_id)?;
        let name = at.name.as_deref()?;
        match name {
            "char[]" => return char_array_text(snapshot, id),
            "byte[]" => return byte_text(snapshot, id),
            // One that cannot be read has no name.
            name if TEXT_CLASSES.contains(&name) => return extract_string_value(snapshot, id),
            _ => {}
        }
        let found = by_fields(snapshot, id, name)
            .or_else(|| names_jdk::by_class(snapshot, id, class_id, name));
        if let Some(found) = found {
            return found;
        }
        class_id = at.super_class_id;
    }
    None
}

/// The printable ASCII characters of a `byte[]`, a dot for each other byte.
fn byte_text(snapshot: &impl Snapshot, id: ObjectId) -> Option<String> {
    let object = snapshot.object(id)?;
    let ObjectKind::PrimitiveArray {
        element_type: field_types::BYTE,
        length,
    } = object.kind()
    else {
        return None;
    };
    let bytes = object.field_data();
    // No data for an array that has elements means it was not retained.
    if bytes.is_empty() && length != 0 {
        return None;
    }
    let bytes = &bytes[..bytes.len().min(SHOWN)];
    if bytes.iter().all(|&byte| byte == 0) {
        return Some(String::new());
    }
    let shown = |&byte: &u8| match byte {
        32..=126 => char::from(byte),
        _ => '.',
    };
    Some(bytes.iter().map(shown).collect())
}

/// `None` if `class` has no names of its own.
fn by_fields(snapshot: &impl Snapshot, id: ObjectId, class: &str) -> Option<Option<String>> {
    let read = || fields(snapshot, id);
    Some(match class {
        "java.lang.Boolean"
        | "java.lang.Byte"
        | "java.lang.Short"
        | "java.lang.Character"
        | "java.lang.Integer"
        | "java.lang.Long"
        | "java.lang.Float"
        | "java.lang.Double"
        | "java.util.concurrent.atomic.AtomicInteger"
        | "java.util.concurrent.atomic.AtomicLong" => read()?.get("value").and_then(value_text),
        "java.util.concurrent.atomic.LongAdder" => long_adder(snapshot, id),
        "java.lang.Enum"
        | "java.lang.Thread"
        | "java.lang.ThreadGroup"
        | "java.lang.Module"
        | "java.lang.Class" => read()?.text("name"),
        // As MAT: only a field `name` is read, which `Package` has from its
        // superclass since Java 9.
        "java.lang.Package" => read()?.text("name"),
        "java.lang.ProcessEnvironment$ExternalData" => read()?.text("str"),
        "java.lang.invoke.MemberName" => {
            let fields = read()?;
            let class = fields.reference("clazz").and_then(|to| snapshot.class(to));
            class
                .and_then(|class| class.name.as_deref())
                .zip(fields.text("name"))
                .map(|(class, name)| format!("{class}.{name}"))
        }
        "java.net.URI" => uri(&read()?),
        "java.net.URL" => url(&read()?),
        "java.util.Locale" => {
            let fields = read()?;
            // The tag, once the program asked for it.
            match (fields.text("languageTag"), fields.reference("baseLocale")) {
                (Some(tag), _) => Some(tag),
                (None, Some(base)) => locale(&self::fields(snapshot, base)?),
                // As MAT: an older `Locale`, with fields of its own, has none.
                (None, None) => None,
            }
        }
        "sun.util.locale.BaseLocale" => locale(&read()?),
        "java.lang.reflect.Field" | "java.lang.reflect.Method" => member(&read()?, false),
        "java.lang.reflect.Constructor" => member(&read()?, true),
        _ => return None,
    })
}

/// A string made when first asked for, or else the parts it is made of.
fn uri(fields: &Fields<'_, impl Snapshot>) -> Option<String> {
    if let Some(text) = fields.text("string") {
        return Some(text);
    }
    let mut text = format!("{}:", fields.text("scheme")?);
    match fields.text("schemeSpecificPart") {
        Some(part) => text.push_str(&part),
        None => {
            if let Some(authority) = fields.text("authority") {
                text = format!("{text}//{authority}");
            }
            text.push_str(&fields.text("path").unwrap_or_default());
            if let Some(query) = fields.text("query") {
                text = format!("{text}?{query}");
            }
        }
    }
    if let Some(fragment) = fields.text("fragment") {
        text = format!("{text}#{fragment}");
    }
    Some(text)
}

/// As Java writes it; as MAT, the file alone where there is no protocol.
fn url(fields: &Fields<'_, impl Snapshot>) -> Option<String> {
    let file = fields.text("file");
    let Some(protocol) = fields.text("protocol") else {
        return file;
    };
    // No authority and an empty one are written apart.
    let authority = fields
        .text("authority")
        .map_or_else(String::new, |authority| format!("//{authority}"));
    let place = fields
        .text("ref")
        .map_or_else(String::new, |place| format!("#{place}"));
    Some(format!(
        "{protocol}:{authority}{}{place}",
        file.unwrap_or_default()
    ))
}

/// The bits of `java.lang.reflect.Modifier`, in the order Java writes them.
const MODIFIERS: [(i64, &str); 12] = [
    (0x1, "public"),
    (0x4, "protected"),
    (0x2, "private"),
    (0x400, "abstract"),
    (0x8, "static"),
    (0x10, "final"),
    (0x80, "transient"),
    (0x40, "volatile"),
    (0x20, "synchronized"),
    (0x100, "native"),
    (0x800, "strictfp"),
    (0x200, "interface"),
];

/// A field, method or constructor as its declaration starts. As MAT: a
/// primitive type is left blank, as the dump has no class of that name; a
/// field's class or type the dump does not hold is left out; and a method or
/// constructor with such a parameter, or a constructor without its class, has
/// no name.
fn member<S: Snapshot>(fields: &Fields<'_, S>, constructor: bool) -> Option<String> {
    let snapshot = fields.snapshot;
    let held = |id: &ObjectId| snapshot.number_of(*id).is_some();
    let type_name = |id: ObjectId| {
        let class = snapshot.class(id);
        class.and_then(|class| class.name.as_deref()).unwrap_or("")
    };
    let bits = fields.long("modifiers")?;
    let mut words: Vec<String> = MODIFIERS
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|&(_, word)| word.to_string())
        .collect();
    let class = fields.reference("clazz").and_then(|id| snapshot.class(id));
    let class = class.and_then(|class| class.name.as_deref());
    if constructor {
        words.push(class?.to_string());
    } else {
        // A field has a type, a method what it returns.
        let of = fields.get("type").map_or("returnType", |_| "type");
        if let Some(of) = fields.reference(of).filter(held) {
            words.push(type_name(of).to_string());
        }
        let name = fields.text("name")?;
        words.push(match class {
            Some(class) => format!("{class}.{name}"),
            None => name,
        });
    }
    let mut text = words.join(" ");
    // A field has no parameters.
    if fields.get("type").is_none() {
        let mut parameters = Vec::new();
        if let Some(array) = fields.reference("parameterTypes") {
            for id in snapshot.elements(snapshot.number_of(array)?) {
                parameters.push(type_name(id.filter(held)?));
            }
        }
        text = format!("{text}({})", parameters.join(","));
    }
    Some(text)
}

pub(super) fn value_text(value: &FieldValue) -> Option<String> {
    Some(match *value {
        FieldValue::Boolean(v) => v.to_string(),
        FieldValue::Byte(v) => v.to_string(),
        FieldValue::Short(v) => v.to_string(),
        FieldValue::Char(v) => String::from_utf16_lossy(&[v]),
        FieldValue::Int(v) => v.to_string(),
        FieldValue::Long(v) => v.to_string(),
        FieldValue::Float(v) => decimal(v),
        FieldValue::Double(v) => decimal(v),
        FieldValue::ObjectRef(_) => return None,
    })
}

/// A `LongAdder` is its base and the counts of its cells.
fn long_adder(snapshot: &impl Snapshot, id: ObjectId) -> Option<String> {
    let fields = fields(snapshot, id)?;
    let mut sum = fields.long("base")?;
    if let Some(cells) = fields.reference("cells") {
        let cells = snapshot.number_of(cells)?;
        for cell in snapshot.elements(cells).flatten() {
            sum = sum.wrapping_add(self::fields(snapshot, cell)?.long("value")?);
        }
    }
    Some(sum.to_string())
}

/// `language_COUNTRY_variant`, as far as it goes.
fn locale(fields: &Fields<'_, impl Snapshot>) -> Option<String> {
    let part = |name| fields.text(name).unwrap_or_default();
    let language = part("language");
    let country = match part("region") {
        region if region.is_empty() => part("country"),
        region => region,
    };
    let mut parts = vec![language, part("script"), country, part("variant")];
    while parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    // A script takes a place only if there is one.
    if parts.get(1).is_some_and(String::is_empty) {
        parts.remove(1);
    }
    // The root locale's is empty.
    Some(parts.join("_"))
}
