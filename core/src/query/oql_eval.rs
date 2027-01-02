//! The values of OQL expressions (docs/parity/specs/P5-01-oql-expressions.md).
//! An expression never fails: what cannot be computed is null.

use super::links::ThreadLocals;
use super::types::{
    Arithmetic, Attribute, CellValue, ClassPattern, ComparisonOp, Expr, Function, InList, Kind,
    Method, Query, SelectKind, Source,
};
use crate::analysis::string_analysis::extract_string_value;
use crate::graph::{gc_root_path::GcRootPathIndex, DominatorTree};
use crate::hprof::{field_types, FieldValue, ObjectId, ObjectKind};
use crate::snapshot::Snapshot;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// Objects written at each end of a `@gcRootPath` too long to write whole.
const PATH_END_OBJECTS: usize = 30;
/// Elements a cell writes of a list.
const LIST_SHOWN: usize = 20;

#[derive(Debug, Clone)]
pub(super) enum Val {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Char(char),
    Str(String),
    /// `@objectId`: the address, shown as ids are.
    Id(ObjectId),
    Address(u64),
    Object(ObjectId),
    List(Vec<Val>),
    /// One of `@outboundReferences`.
    Reference(Arc<str>, u64),
    /// A GC root path of which only the ends are written.
    CutPath(String),
}

/// What the evaluation of one statement's expressions shares.
pub(super) struct Shared<'a> {
    /// Write every GC root path whole.
    pub full_paths: bool,
    pub dominator: Option<&'a DominatorTree>,
    /// Built once, and shared by the threads that make rows.
    pub gc_root_paths: OnceLock<GcRootPathIndex>,
    pub thread_locals: OnceLock<Box<ThreadLocals>>,
}

/// Evaluates the expressions of one `SELECT`.
pub(super) struct Eval<'a, G> {
    pub graph: &'a G,
    pub shared: &'a Shared<'a>,
    pub alias: Option<&'a str>,
    /// What each `IN (SELECT ...)` gives, by the address of its query.
    pub subqueries: Arc<HashMap<usize, Vec<Val>>>,
}

impl<G: Snapshot> Eval<'_, G> {
    /// Whether `expr` names the current object itself.
    pub fn is_this(&self, expr: &Expr) -> bool {
        match expr {
            Expr::This => true,
            Expr::Name(name) => Some(name.as_str()) == self.alias,
            _ => false,
        }
    }

    /// `this` is the current object, if there is one.
    pub fn value(&self, expr: &Expr, this: Option<ObjectId>) -> Val {
        let value = |expr: &Expr| self.value(expr, this);
        match expr {
            Expr::Null => Val::Null,
            Expr::Bool(b) => Val::Bool(*b),
            Expr::Int(n) => Val::Int(*n),
            Expr::Float(n) => Val::Float(*n),
            Expr::Char(c) => Val::Char(*c),
            Expr::Str(s) => Val::Str(s.clone()),
            Expr::Address(a) => Val::Address(*a),
            Expr::This => this.map_or(Val::Null, Val::Object),
            Expr::Name(_) if self.is_this(expr) => this.map_or(Val::Null, Val::Object),
            Expr::Name(name) => this.map_or(Val::Null, |id| self.field(id, name)),
            Expr::Field(base, name) => match value(base) {
                Val::Object(id) => self.field(id, name),
                _ => Val::Null,
            },
            Expr::Attribute(base, attribute) => match value(base) {
                Val::Object(id) => self.attribute(id, *attribute),
                Val::List(items) if *attribute == Attribute::Length => Val::Int(items.len() as i64),
                Val::Reference(name, address) => self.of_reference(&name, address, *attribute),
                _ => Val::Null,
            },
            Expr::Method(base, method) => {
                let base = value(base);
                let at = |at: &Expr| integer(&value(at));
                match &**method {
                    Method::Get(index) => self.get(&base, at(index)),
                    Method::ValueAt(index) => self.value_at(&base, at(index)),
                    Method::HasSuperClass => self.has_super_class(&base),
                    Method::IsArrayType => self.is_array_type(&base),
                }
            }
            Expr::Index(base, at) => {
                let base = value(base);
                let Some((length, at)) = self.length(&base).zip(integer(&value(at))) else {
                    return Val::Null;
                };
                match usize::try_from(at) {
                    Ok(at) if at < length => self.element(&base, at),
                    _ => Val::Null,
                }
            }
            Expr::Slice(base, from, to) => {
                let base = value(base);
                let ends = integer(&value(from)).zip(integer(&value(to)));
                let Some((length, (from, to))) = self.length(&base).zip(ends) else {
                    return Val::Null;
                };
                // As MAT: a negative end counts from the last element, and the
                // slice is cut to the elements there are.
                let place = |at: i64| if at < 0 { at + length as i64 } else { at };
                let from = place(from).max(0);
                let to = place(to).min(length as i64 - 1);
                Val::List(
                    (from..=to)
                        .map(|at| self.element(&base, at as usize))
                        .collect(),
                )
            }
            Expr::Call(function, argument) => self.call(*function, value(argument)),
            Expr::Negate(inner) => match value(inner) {
                Val::Float(n) => Val::Float(-n),
                other => integer(&other).map_or(Val::Null, |n| Val::Int(n.wrapping_neg())),
            },
            Expr::Arithmetic(left, op, right) => arithmetic(&value(left), *op, &value(right)),
            Expr::Compare(left, op, right) => {
                Val::Bool(self.compare(&value(left), *op, &value(right)))
            }
            Expr::And(left, right) => Val::Bool(self.holds(left, this) && self.holds(right, this)),
            Expr::Or(left, right) => Val::Bool(self.holds(left, this) || self.holds(right, this)),
            Expr::Matches(inner, pattern, not) => Val::Bool(
                self.text(&value(inner))
                    .is_some_and(|text| pattern.0.is_match(&text))
                    != *not,
            ),
            Expr::Contains(inner, part) => Val::Bool(
                self.text(&value(inner))
                    .is_some_and(|text| text.contains(part)),
            ),
            Expr::In(inner, list, not) => {
                let wanted = value(inner);
                let equal = |other: &Val| self.compare(&wanted, ComparisonOp::Eq, other);
                let found = match list {
                    InList::Values(values) => values.iter().any(|v| equal(&value(v))),
                    InList::Query(query) => self
                        .subqueries
                        .get(&key(query))
                        .is_some_and(|values| values.iter().any(equal)),
                };
                Val::Bool(found != *not)
            }
            Expr::InstanceOf(inner, pattern) => Val::Bool(match value(inner) {
                Val::Object(id) => self.graph.object(id).is_some_and(|object| {
                    matches_class_pattern(self.graph, object.class_id(), pattern, true)
                }),
                _ => false,
            }),
            Expr::Implements(inner, kind) => Val::Bool(match value(inner) {
                Val::Object(id) => self.is_a(id, *kind),
                _ => false,
            }),
            Expr::IsNull(inner, not) => {
                // Whether there is a path, without writing it out.
                let null = match &**inner {
                    Expr::Attribute(base, Attribute::GcRootPath) => match value(base) {
                        Val::Object(id) => !self.paths().is_reached(id),
                        _ => true,
                    },
                    inner => matches!(value(inner), Val::Null),
                };
                Val::Bool(null != *not)
            }
        }
    }

    fn is_a(&self, id: ObjectId, kind: Kind) -> bool {
        let Some(object) = self.graph.object(id) else {
            return false;
        };
        let class = self.graph.class(id).is_some();
        let instance = !class && matches!(object.kind(), ObjectKind::Instance);
        match kind {
            Kind::Object => true,
            Kind::Class => class,
            Kind::Instance => instance,
            Kind::ClassLoader => {
                let loader = ClassPattern::Exact("java.lang.ClassLoader".into());
                instance && matches_class_pattern(self.graph, object.class_id(), &loader, true)
            }
            Kind::Array => !class && !matches!(object.kind(), ObjectKind::Instance),
            Kind::ObjectArray => matches!(object.kind(), ObjectKind::ObjectArray { .. }),
            Kind::PrimitiveArray => matches!(object.kind(), ObjectKind::PrimitiveArray { .. }),
        }
    }

    pub fn holds(&self, expr: &Expr, this: Option<ObjectId>) -> bool {
        matches!(self.value(expr, this), Val::Bool(true))
    }

    /// A value as a table shows it. A string object reached through a field
    /// is shown as its text; the current object is shown as itself.
    pub fn cell(&self, value: Val, this: bool) -> CellValue {
        match value {
            Val::Null => CellValue::Null,
            Val::Bool(b) => CellValue::Bool(b),
            Val::Int(n) => CellValue::Int(n),
            Val::Float(n) => CellValue::Str(n.to_string()),
            Val::Char(c) => CellValue::Str(c.to_string()),
            Val::Str(s) | Val::CutPath(s) => CellValue::Str(s),
            Val::Id(id) => CellValue::Id(id),
            Val::Address(a) | Val::Reference(_, a) => CellValue::Str(format!("0x{a:08X}")),
            Val::Object(id) => match extract_string_value(self.graph, id) {
                Some(text) if !this => CellValue::Str(text),
                _ => CellValue::Id(id),
            },
            Val::List(items) => {
                let more = items.len().saturating_sub(LIST_SHOWN);
                let mut shown: Vec<String> = items
                    .into_iter()
                    .take(LIST_SHOWN)
                    .map(|item| match item {
                        Val::Object(id) | Val::Id(id) => format!("0x{id:x}"),
                        other => match self.cell(other, false) {
                            CellValue::Str(s) => s,
                            CellValue::Int(n) => n.to_string(),
                            CellValue::Bool(b) => b.to_string(),
                            _ => "null".into(),
                        },
                    })
                    .collect();
                if more > 0 {
                    shown.push(format!("{more} more"));
                }
                CellValue::Str(format!("[{}]", shown.join(", ")))
            }
        }
    }

    pub(super) fn paths(&self) -> &GcRootPathIndex {
        self.shared
            .gc_root_paths
            .get_or_init(|| GcRootPathIndex::new(self.graph))
    }

    /// A field of an object, or a static field of a class object.
    fn field(&self, id: ObjectId, name: &str) -> Val {
        let value = if self.graph.class(id).is_some() {
            self.graph
                .statics(id)
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, value)| value.clone())
        } else {
            self.graph
                .object(id)
                .and_then(|object| self.graph.field(object, name))
        };
        match value {
            None | Some(FieldValue::ObjectRef(None)) => Val::Null,
            Some(FieldValue::ObjectRef(Some(to))) => Val::Object(to),
            Some(FieldValue::Boolean(b)) => Val::Bool(b),
            Some(FieldValue::Byte(n)) => Val::Int(n.into()),
            Some(FieldValue::Short(n)) => Val::Int(n.into()),
            Some(FieldValue::Int(n)) => Val::Int(n.into()),
            Some(FieldValue::Long(n)) => Val::Int(n),
            Some(FieldValue::Char(c)) => char::from_u32(c.into()).map_or(Val::Null, Val::Char),
            // The shortest text of the 32 bits, not of their 64 bit value.
            Some(FieldValue::Float(n)) => n.to_string().parse().map_or(Val::Null, Val::Float),
            Some(FieldValue::Double(n)) => Val::Float(n),
        }
    }

    pub(super) fn attribute(&self, id: ObjectId, attribute: Attribute) -> Val {
        let graph = self.graph;
        let object = graph.object(id);
        let int = |n: u64| Val::Int(n as i64);
        match attribute {
            Attribute::ObjectId => Val::Id(id),
            Attribute::ObjectAddress => Val::Address(id),
            Attribute::ClassName => object.map_or(Val::Null, |object| {
                let name = graph.class_name(object.class_id());
                Val::Str(name.unwrap_or("<unknown>").to_string())
            }),
            Attribute::ShallowSize => object.map_or(Val::Null, |object| int(object.shallow_size())),
            Attribute::RetainedSize => self
                .shared
                .dominator
                .map_or(Val::Null, |tree| int(tree.retained_size(id))),
            Attribute::ToString | Attribute::ClassSpecificName => self.specific_name(id),
            Attribute::Length => match object.map(|object| object.kind()) {
                Some(ObjectKind::ObjectArray { length })
                | Some(ObjectKind::PrimitiveArray { length, .. }) => int(length.into()),
                _ => Val::Null,
            },
            Attribute::Name => match graph.class(id).and_then(|class| class.name.clone()) {
                Some(name) => Val::Str(name),
                None => Val::Null,
            },
            Attribute::GcRootPath => self.gc_root_path(id),
            Attribute::Clazz => self.class_of(id),
            Attribute::TechnicalName => self.technical_name(id).map_or(Val::Null, Val::Str),
            Attribute::DisplayName => self.display_name(id),
            Attribute::OutboundReferences => self.outbound_references(id),
            // Only a reference has one.
            Attribute::Object => Val::Null,
            Attribute::ValueArray => self.value_array(id),
            Attribute::ReferenceArray => self.reference_array(id),
            Attribute::ClassLoaderId => graph
                .class(id)
                .map_or(Val::Null, |class| Val::Address(class.class_loader_id)),
            Attribute::DefinedClasses => self.defined_classes(id),
        }
    }

    fn gc_root_path(&self, id: ObjectId) -> Val {
        let Some(path) = self.paths().shortest_gc_root_path(id, usize::MAX) else {
            return Val::Null;
        };
        let length = path.frames.len();
        let cut =
            (!self.shared.full_paths && length > 2 * PATH_END_OBJECTS).then_some(PATH_END_OBJECTS);
        let name = |id: &ObjectId| match self.graph.object(*id) {
            Some(object) => self
                .graph
                .class_name(object.class_id())
                .unwrap_or("<unknown>")
                .to_string(),
            None => format!("<unknown object id={id}>"),
        };
        let mut frames = vec![format!("GcRoot/{:?}", path.root_kind)];
        match cut {
            Some(ends) => {
                frames.extend(path.frames[..ends].iter().map(name));
                frames.push(format!(
                    "[{} of {length} objects omitted]",
                    length - 2 * ends
                ));
                frames.extend(path.frames[length - ends..].iter().map(name));
                Val::CutPath(frames.join(" -> "))
            }
            None => {
                frames.extend(path.frames.iter().map(name));
                Val::Str(frames.join(" -> "))
            }
        }
    }

    fn call(&self, function: Function, argument: Val) -> Val {
        match function {
            Function::Outbounds => self.neighbours(argument, |id| self.graph.outbounds(id)),
            Function::Inbounds => self.neighbours(argument, |id| self.graph.inbounds(id)),
            // `check` refuses these two without a tree.
            Function::Dominators => self.neighbours(argument, |id| {
                let tree = self.shared.dominator;
                tree.map_or_else(Vec::new, |tree| tree.dominated_by(id).collect())
            }),
            Function::DominatorOf => self.dominator_of(argument),
            Function::Eval => argument,
            Function::ToString => match argument {
                Val::Null => Val::Null,
                Val::Object(id) => self.attribute(id, Attribute::ToString),
                other => match self.cell(other, false) {
                    CellValue::Str(s) => Val::Str(s),
                    CellValue::Int(n) => Val::Str(n.to_string()),
                    CellValue::Bool(b) => Val::Str(b.to_string()),
                    _ => Val::Null,
                },
            },
            Function::ToHex => match argument {
                Val::Id(a) | Val::Address(a) => Val::Str(format!("0x{a:x}")),
                other => integer(&other).map_or(Val::Null, |n| Val::Str(format!("0x{n:x}"))),
            },
            Function::ClassOf => match argument {
                Val::Object(id) => self.class_of(id),
                _ => Val::Null,
            },
        }
    }

    /// The elements of an array or a list.
    fn length(&self, value: &Val) -> Option<usize> {
        match value {
            Val::List(items) => Some(items.len()),
            Val::Object(id) => match self.graph.object(*id)?.kind() {
                ObjectKind::ObjectArray { length } | ObjectKind::PrimitiveArray { length, .. } => {
                    Some(length as usize)
                }
                ObjectKind::Instance => None,
            },
            _ => None,
        }
    }

    /// Element `at`, which is below [`Self::length`].
    pub(super) fn element(&self, base: &Val, at: usize) -> Val {
        let id = match base {
            Val::List(items) => return items.get(at).cloned().unwrap_or(Val::Null),
            Val::Object(id) => *id,
            _ => return Val::Null,
        };
        let Some(object) = self.graph.object(id) else {
            return Val::Null;
        };
        let ObjectKind::PrimitiveArray { element_type, .. } = object.kind() else {
            let element = self
                .graph
                .number_of(id)
                .and_then(|number| self.graph.element(number, at));
            return element.flatten().map_or(Val::Null, Val::Object);
        };
        primitive(element_type, object.field_data(), at).unwrap_or(Val::Null)
    }

    /// The text `LIKE`, `=~` and `CONTAINS` look at.
    fn text(&self, value: &Val) -> Option<String> {
        match value {
            Val::Str(s) | Val::CutPath(s) => Some(s.clone()),
            Val::Char(c) => Some(c.to_string()),
            Val::Object(id) => extract_string_value(self.graph, *id).or_else(|| {
                match self.attribute(*id, Attribute::ToString) {
                    Val::Str(name) => Some(name),
                    _ => None,
                }
            }),
            _ => None,
        }
    }

    fn compare(&self, left: &Val, op: ComparisonOp, right: &Val) -> bool {
        match op {
            ComparisonOp::Eq => self.equal(left, right),
            ComparisonOp::Ne => !self.equal(left, right),
            _ => {
                let order = match (left, right) {
                    (Val::Float(_), _) | (_, Val::Float(_)) => float(left)
                        .zip(float(right))
                        .and_then(|(l, r)| l.partial_cmp(&r)),
                    _ => integer(left).zip(integer(right)).map(|(l, r)| l.cmp(&r)),
                };
                order.is_some_and(|order| match op {
                    ComparisonOp::Gt => order.is_gt(),
                    ComparisonOp::Lt => order.is_lt(),
                    ComparisonOp::Ge => order.is_ge(),
                    _ => order.is_le(),
                })
            }
        }
    }

    /// A string object equals its text, and any object its address.
    fn equal(&self, left: &Val, right: &Val) -> bool {
        match (left, right) {
            (Val::Null, Val::Null) => true,
            (Val::Null, _) | (_, Val::Null) => false,
            (Val::Bool(l), Val::Bool(r)) => l == r,
            (Val::Object(l), Val::Object(r)) => l == r,
            (Val::Object(id), Val::Str(text)) | (Val::Str(text), Val::Object(id)) => {
                extract_string_value(self.graph, *id).as_deref() == Some(text)
            }
            (Val::Object(id), other) | (other, Val::Object(id)) => {
                integer(other) == Some(*id as i64)
            }
            (Val::Str(l), Val::Str(r)) => l == r,
            (Val::Str(s), Val::Char(c)) | (Val::Char(c), Val::Str(s)) => {
                s.chars().eq(std::iter::once(*c))
            }
            (Val::Address(a), Val::Str(s)) | (Val::Str(s), Val::Address(a)) => {
                s.eq_ignore_ascii_case(&format!("0x{a:08x}"))
            }
            (Val::Float(_), _) | (_, Val::Float(_)) => {
                float(left).is_some_and(|l| Some(l) == float(right))
            }
            _ => integer(left).is_some_and(|l| Some(l) == integer(right)),
        }
    }
}

/// A whole number: also a char, an address or an id.
pub(super) fn integer(value: &Val) -> Option<i64> {
    match value {
        Val::Int(n) => Some(*n),
        Val::Char(c) => Some(i64::from(u32::from(*c))),
        Val::Id(a) | Val::Address(a) => Some(*a as i64),
        _ => None,
    }
}

fn float(value: &Val) -> Option<f64> {
    match value {
        Val::Float(n) => Some(*n),
        other => integer(other).map(|n| n as f64),
    }
}

/// `/` is never a whole division, as in MAT.
fn arithmetic(left: &Val, op: Arithmetic, right: &Val) -> Val {
    let fraction = |value: &Val| matches!(value, Val::Float(_));
    if op == Arithmetic::Divide || fraction(left) || fraction(right) {
        let Some((l, r)) = float(left).zip(float(right)) else {
            return Val::Null;
        };
        return Val::Float(match op {
            Arithmetic::Add => l + r,
            Arithmetic::Subtract => l - r,
            Arithmetic::Multiply => l * r,
            Arithmetic::Divide => l / r,
        });
    }
    let Some((l, r)) = integer(left).zip(integer(right)) else {
        return Val::Null;
    };
    match op {
        Arithmetic::Add => Val::Int(l.wrapping_add(r)),
        Arithmetic::Subtract => Val::Int(l.wrapping_sub(r)),
        Arithmetic::Multiply => Val::Int(l.wrapping_mul(r)),
        Arithmetic::Divide => unreachable!("done above"),
    }
}

/// Element `at` of a primitive array's bytes, if they are kept.
pub(super) fn primitive(element_type: u8, data: &[u8], at: usize) -> Option<Val> {
    let size = match element_type {
        field_types::BOOLEAN | field_types::BYTE => 1,
        field_types::CHAR | field_types::SHORT => 2,
        field_types::INT | field_types::FLOAT => 4,
        _ => 8,
    };
    let bytes = data.get(at * size..(at + 1) * size)?;
    let mut wide = [0; 8];
    wide[8 - size..].copy_from_slice(bytes);
    let bits = u64::from_be_bytes(wide);
    Some(match element_type {
        field_types::BOOLEAN => Val::Bool(bits != 0),
        field_types::BYTE => Val::Int((bits as i8).into()),
        field_types::SHORT => Val::Int((bits as i16).into()),
        field_types::INT => Val::Int((bits as i32).into()),
        field_types::LONG => Val::Int(bits as i64),
        field_types::CHAR => char::from_u32(bits as u32).map_or(Val::Null, Val::Char),
        field_types::FLOAT => Val::Float(f32::from_bits(bits as u32).to_string().parse().ok()?),
        _ => Val::Float(f64::from_bits(bits)),
    })
}

pub(super) fn key(query: &Query) -> usize {
    query as *const Query as usize
}

pub(super) fn matches_class_pattern(
    graph: &impl Snapshot,
    class_id: ObjectId,
    pattern: &ClassPattern,
    include_superclasses: bool,
) -> bool {
    let mut current = class_id;
    // Bounded: a damaged dump can name a class as its own superclass.
    for _ in 0..1000 {
        let named = graph.class_name(current).is_some_and(|name| match pattern {
            ClassPattern::Exact(expected) => name == expected,
            ClassPattern::Regex(pattern) => pattern.0.is_match(name),
            ClassPattern::Glob(glob) => glob_match(glob, name),
        });
        if named {
            return true;
        }
        match graph.class(current) {
            Some(class) if include_superclasses && class.super_class_id != 0 => {
                current = class.super_class_id;
            }
            _ => break,
        }
    }
    false
}

/// Each `*` stands for any text, also none.
fn glob_match(pattern: &str, value: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('*') else {
        return pattern == value;
    };
    let (middle, suffix) = rest.rsplit_once('*').unwrap_or(("", rest));
    let Some(mut value) = value
        .strip_prefix(prefix)
        .and_then(|value| value.strip_suffix(suffix))
    else {
        return false;
    };
    // Taking the first place where a part occurs leaves the most for the next one.
    middle.split('*').all(|part| {
        let found = value.find(part);
        if let Some(at) = found {
            value = &value[at + part.len()..];
        }
        found.is_some()
    })
}

/// Calls `seen` for every expression of `query`, and of its sub-selects.
pub(super) fn walk_query<'q>(query: &'q Query, seen: &mut impl FnMut(&'q Query, &'q Expr)) {
    match &query.select.kind {
        SelectKind::All => {}
        SelectKind::Objects(expr) => walk_expr(query, expr, seen),
        SelectKind::Items(items) => {
            for item in items {
                walk_expr(query, &item.expr, seen);
            }
        }
    }
    match &query.from.source {
        Source::Query(inner) => walk_query(inner, seen),
        Source::Objects(objects) => {
            for expr in objects {
                walk_expr(query, expr, seen);
            }
        }
        Source::Classes(_) => {}
    }
    if let Some(filter) = &query.filter {
        walk_expr(query, filter, seen);
    }
}

fn walk_expr<'q>(query: &'q Query, expr: &'q Expr, seen: &mut impl FnMut(&'q Query, &'q Expr)) {
    seen(query, expr);
    let mut walk = |expr: &'q Expr| walk_expr(query, expr, seen);
    match expr {
        Expr::Null
        | Expr::Bool(_)
        | Expr::Int(_)
        | Expr::Float(_)
        | Expr::Char(_)
        | Expr::Str(_)
        | Expr::Address(_)
        | Expr::This
        | Expr::Name(_) => {}
        Expr::Method(a, method) => {
            walk(a);
            if let Method::Get(at) | Method::ValueAt(at) = &**method {
                walk(at);
            }
        }
        Expr::Field(a, _)
        | Expr::Attribute(a, _)
        | Expr::Call(_, a)
        | Expr::Negate(a)
        | Expr::Matches(a, ..)
        | Expr::Contains(a, _)
        | Expr::InstanceOf(a, _)
        | Expr::Implements(a, _)
        | Expr::IsNull(a, _) => walk(a),
        Expr::Index(a, b)
        | Expr::Arithmetic(a, _, b)
        | Expr::Compare(a, _, b)
        | Expr::And(a, b)
        | Expr::Or(a, b) => {
            walk(a);
            walk(b);
        }
        Expr::Slice(a, b, c) => {
            walk(a);
            walk(b);
            walk(c);
        }
        Expr::In(a, list, _) => {
            walk(a);
            match list {
                InList::Values(values) => values.iter().for_each(walk),
                InList::Query(inner) => walk_query(inner, seen),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    #[test]
    fn a_star_in_a_class_pattern_is_any_text_in_any_place() {
        for (pattern, value, fits) in [
            ("a.*", "a.B", true),
            ("*.B", "a.B", true),
            ("a.*B", "a.B", true),
            ("*String*", "java.lang.StringBuilder", true),
            ("*String*", "java.lang.Object", false),
            ("*a*b*c", "xaybzc", true),
            ("*a*b*c", "xbyazc", false),
            ("**", "a", true),
            ("*", "", true),
            // The two ends do not share a letter.
            ("ab*ba", "aba", false),
            ("a*b*b", "ab", false),
            (
                "*\u{f6}*\u{1D518}*",
                "Gr\u{f6}\u{df}e\u{1D518}\u{3a9}",
                true,
            ),
        ] {
            assert_eq!(glob_match(pattern, value), fits, "{pattern} on {value}");
        }
    }
}
