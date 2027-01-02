//! What OQL functions, attributes and methods read from an object
//! (docs/parity/specs/P5-02-oql-functions.md).

use super::links::{each_reference, thread_locals};
use super::oql_eval::{integer, matches_class_pattern, primitive, Eval, Val};
use super::synth::synth_to_string;
use super::types::{Attribute, CellValue, ClassPattern};
use crate::hprof::{ObjectId, ObjectKind};
use crate::snapshot::Snapshot;

/// UTF-16 units of an object's name that `@displayName` keeps.
const DISPLAY_NAME_UNITS: usize = 256;

impl<G: Snapshot> Eval<'_, G> {
    /// The object a function's argument names, also by its address.
    fn named(&self, value: &Val) -> Option<ObjectId> {
        let id = match value {
            Val::Object(id) | Val::Id(id) | Val::Address(id) => *id,
            Val::Int(address) => u64::try_from(*address).ok()?,
            _ => return None,
        };
        self.graph.object(id).map(|_| id)
    }

    /// The list `of` gives for the object `argument` names. An address without
    /// an object has none.
    pub(super) fn neighbours(&self, argument: Val, of: impl Fn(ObjectId) -> Vec<ObjectId>) -> Val {
        match self.named(&argument) {
            Some(id) => Val::List(of(id).into_iter().map(Val::Object).collect()),
            // A negative number is no address.
            None if integer(&argument).is_some() && !matches!(argument, Val::Int(..0)) => {
                Val::List(Vec::new())
            }
            None => Val::Null,
        }
    }

    /// Null for an object no other object dominates.
    pub(super) fn dominator_of(&self, argument: Val) -> Val {
        self.named(&argument)
            .zip(self.shared.dominator)
            .and_then(|(id, tree)| tree.immediate_dominator(id))
            .filter(|&dominator| self.graph.object(dominator).is_some())
            .map_or(Val::Null, Val::Object)
    }

    pub(super) fn class_of(&self, id: ObjectId) -> Val {
        let object = self.graph.object(id);
        object.map_or(Val::Null, |object| Val::Object(object.class_id()))
    }

    /// What `toString` and `@classSpecificName` give.
    pub(super) fn specific_name(&self, id: ObjectId) -> Val {
        match synth_to_string(self.graph, id) {
            CellValue::Str(name) => Val::Str(name),
            _ => Val::Null,
        }
    }

    /// `java.lang.Object[3] @ 0x...`, `class java.util.ArrayList @ 0x...`.
    pub(super) fn technical_name(&self, id: ObjectId) -> Option<String> {
        if let Some(class) = self.graph.class(id) {
            let name = class.name.as_deref().unwrap_or("<unknown>");
            return Some(format!("class {name} @ 0x{id:x}"));
        }
        let object = self.graph.object(id)?;
        let class = self
            .graph
            .class_name(object.class_id())
            .unwrap_or("<unknown>");
        let name = match object.kind() {
            ObjectKind::ObjectArray { length } | ObjectKind::PrimitiveArray { length, .. } => {
                match class.split_once("[]") {
                    Some((of, rest)) => format!("{of}[{length}]{rest}"),
                    None => class.to_string(),
                }
            }
            ObjectKind::Instance => class.to_string(),
        };
        Some(format!("{name} @ 0x{id:x}"))
    }

    /// The technical name, with two blanks and the object's own name after it,
    /// cut as MAT cuts it.
    pub(super) fn display_name(&self, id: ObjectId) -> Val {
        let Some(mut name) = self.technical_name(id) else {
            return Val::Null;
        };
        if let Val::Str(own) = self.specific_name(id) {
            name.push_str("  ");
            let mut units = 0;
            let cut = own.char_indices().find(|(_, c)| {
                units += c.len_utf16();
                units > DISPLAY_NAME_UNITS
            });
            match cut {
                Some((at, _)) => {
                    name.push_str(&own[..at]);
                    name.push_str("...");
                }
                None => name.push_str(&own),
            }
        }
        Val::Str(name)
    }

    /// Every reference the object holds, in the order it holds them: its class
    /// first, and a reference held twice is there twice. Nulls are not one.
    pub(super) fn outbound_references(&self, id: ObjectId) -> Val {
        let Some(number) = self.graph.number_of(id) else {
            return Val::Null;
        };
        let locals = self
            .shared
            .thread_locals
            .get_or_init(|| Box::new(thread_locals(self.graph)));
        let mut references = Vec::new();
        each_reference(
            self.graph,
            number,
            |_| true,
            usize::MAX,
            locals,
            |to, name| references.push(Val::Reference(name.into(), to)),
        );
        Val::List(references)
    }

    /// `@name`, `@objectAddress` and `@object` of a reference.
    pub(super) fn of_reference(&self, name: &str, address: u64, attribute: Attribute) -> Val {
        match attribute {
            Attribute::Name => Val::Str(name.to_string()),
            Attribute::ObjectAddress => Val::Address(address),
            Attribute::Object if self.graph.object(address).is_some() => Val::Object(address),
            _ => Val::Null,
        }
    }

    pub(super) fn value_array(&self, id: ObjectId) -> Val {
        let Some(object) = self.graph.object(id) else {
            return Val::Null;
        };
        let ObjectKind::PrimitiveArray {
            element_type,
            length,
        } = object.kind()
        else {
            return Val::Null;
        };
        // An array whose bytes are not kept has no values.
        (0..length as usize)
            .map(|at| primitive(element_type, object.field_data(), at))
            .collect::<Option<Vec<Val>>>()
            .map_or(Val::Null, Val::List)
    }

    /// The addresses an object array holds, 0 for null.
    pub(super) fn reference_array(&self, id: ObjectId) -> Val {
        let Some(number) = self.graph.number_of(id) else {
            return Val::Null;
        };
        if !matches!(
            self.graph.object(id).map(|object| object.kind()),
            Some(ObjectKind::ObjectArray { .. })
        ) {
            return Val::Null;
        }
        let elements = self.graph.elements(number);
        Val::List(elements.map(|to| Val::Address(to.unwrap_or(0))).collect())
    }

    /// The classes a class loader has defined.
    pub(super) fn defined_classes(&self, id: ObjectId) -> Val {
        let loader = ClassPattern::Exact("java.lang.ClassLoader".into());
        let is_loader = self.graph.class(id).is_none()
            && self.graph.object(id).is_some_and(|object| {
                matches_class_pattern(self.graph, object.class_id(), &loader, true)
            });
        if !is_loader {
            return Val::Null;
        }
        let mut classes: Vec<ObjectId> = self
            .graph
            .classes()
            .filter(|class| class.class_loader_id == id)
            .map(|class| class.class_obj_id)
            .filter(|&class| self.graph.number_of(class).is_some())
            .collect();
        classes.sort_unstable();
        Val::List(classes.into_iter().map(Val::Object).collect())
    }

    /// `list.get(i)`.
    pub(super) fn get(&self, base: &Val, at: Option<i64>) -> Val {
        match (base, at.and_then(|at| usize::try_from(at).ok())) {
            (Val::List(items), Some(at)) => items.get(at).cloned().unwrap_or(Val::Null),
            _ => Val::Null,
        }
    }

    /// `array.getValueAt(i)` of a primitive array.
    pub(super) fn value_at(&self, base: &Val, at: Option<i64>) -> Val {
        let Val::Object(id) = base else {
            return Val::Null;
        };
        let at = at.and_then(|at| usize::try_from(at).ok());
        match (self.graph.object(*id).map(|object| object.kind()), at) {
            (Some(ObjectKind::PrimitiveArray { length, .. }), Some(at)) if at < length as usize => {
                self.element(base, at)
            }
            _ => Val::Null,
        }
    }

    pub(super) fn has_super_class(&self, base: &Val) -> Val {
        let class = match base {
            Val::Object(id) => self.graph.class(*id),
            _ => None,
        };
        // No superclass is written as 0.
        class.map_or(Val::Null, |class| Val::Bool(class.super_class_id != 0))
    }

    pub(super) fn is_array_type(&self, base: &Val) -> Val {
        let class = match base {
            Val::Object(id) => self.graph.class(*id),
            _ => None,
        };
        class.map_or(Val::Null, |class| {
            let name = class.name.as_deref();
            Val::Bool(name.is_some_and(|name| name.ends_with("[]")))
        })
    }
}
