use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub select: SelectClause,
    pub from: FromClause,
    pub filter: Option<Expr>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectClause {
    /// `AS RETAINED SET`: the retained set of the objects selected.
    pub retained_set: bool,
    /// `DISTINCT`: each row, or each object, once.
    pub distinct: bool,
    pub kind: SelectKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SelectKind {
    /// `*`
    All,
    /// `OBJECTS x`: the objects `x` gives for each match.
    Objects(Expr),
    /// A table with one column for each item.
    Items(Vec<SelectItem>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectItem {
    pub expr: Expr,
    /// The column's heading: the `AS` name, or the item as it was typed.
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FromClause {
    pub source: Source,
    pub instanceof: bool,
    /// The name of the current object in expressions.
    pub alias: Option<String>,
}

/// Maximum class patterns in a comma-separated `FROM` list (M22 Slice 22.B).
pub const MAX_MULTI_CLASS_FROM_LIST_SIZE: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Classes(Vec<ClassPattern>),
    /// The objects a sub-select gives.
    Query(Box<Query>),
    /// `FROM [OBJECTS] x, y`: the objects the expressions give, which may be
    /// functions: `outbounds(0x1f)`.
    Objects(Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassPattern {
    /// A name as it is, without quotes.
    Exact(String),
    /// A quoted name, as MAT reads it: a regular expression for the whole name.
    Regex(Pattern),
    /// A quoted name that is no regular expression, in which each `*` stands
    /// for any text.
    Glob(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Char(char),
    Str(String),
    /// A hexadecimal literal.
    Address(u64),
    /// The current object.
    This,
    /// The alias of the current object, or else one of its fields.
    Name(String),
    Field(Box<Expr>, String),
    Attribute(Box<Expr>, Attribute),
    Index(Box<Expr>, Box<Expr>),
    /// Both ends are part of the slice.
    Slice(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Function, Box<Expr>),
    /// `x.get(i)` and the other methods.
    Method(Box<Expr>, Box<Method>),
    Negate(Box<Expr>),
    Arithmetic(Box<Expr>, Arithmetic, Box<Expr>),
    Compare(Box<Expr>, ComparisonOp, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    /// `LIKE` and `=~`; the flag negates.
    Matches(Box<Expr>, Pattern, bool),
    Contains(Box<Expr>, String),
    In(Box<Expr>, InList, bool),
    /// `instanceof`: of the class or a subclass of it.
    InstanceOf(Box<Expr>, ClassPattern),
    /// MAT's `implements`: what sort of object it is.
    Implements(Box<Expr>, Kind),
    /// `IS NULL`; the flag negates.
    IsNull(Box<Expr>, bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum InList {
    Values(Vec<Expr>),
    Query(Box<Query>),
}

/// A regular expression, compiled when the query is read.
#[derive(Debug, Clone)]
pub struct Pattern(pub Regex);

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_str() == other.0.as_str()
    }
}

impl Eq for Pattern {}

/// The sorts of object `implements` can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Object,
    Class,
    Instance,
    ClassLoader,
    Array,
    ObjectArray,
    PrimitiveArray,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attribute {
    ObjectId,
    ClassName,
    ShallowSize,
    RetainedSize,
    ObjectAddress,
    ToString,
    GcRootPath,
    Length,
    /// The name of a class object, or of a reference.
    Name,
    /// The class object.
    Clazz,
    TechnicalName,
    ClassSpecificName,
    DisplayName,
    OutboundReferences,
    /// The object a reference points to.
    Object,
    ValueArray,
    ReferenceArray,
    ClassLoaderId,
    DefinedClasses,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    ToString,
    ToHex,
    ClassOf,
    Outbounds,
    Inbounds,
    /// The objects the argument immediately dominates.
    Dominators,
    /// The immediate dominator of the argument.
    DominatorOf,
    Eval,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Method {
    /// Element of a list.
    Get(Expr),
    /// Element of a primitive array.
    ValueAt(Expr),
    HasSuperClass,
    IsArrayType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparisonOp {
    Eq,
    Ne,
    Gt,
    Lt,
    Ge,
    Le,
}

/// A top-level OQL statement: one query, or several joined by `UNION`.
#[derive(Debug, Clone, PartialEq)]
pub enum QueryStatement {
    Single(Query),
    Union(Vec<Query>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<CellValue>>,
    pub total_matched: usize,
    pub truncated: bool,
    /// Rows holding a `@gcRootPath` of which only the two ends are written.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub paths_cut: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl QueryResult {
    /// What was left out to keep GC root paths a usable size, if anything.
    pub fn cut_note(&self) -> Option<String> {
        let mut note = Vec::new();
        if self.rows.len() < self.total_matched {
            note.push(format!(
                "showing {} of {} rows.",
                self.rows.len(),
                self.total_matched
            ));
        }
        if self.paths_cut > 0 {
            note.push(format!(
                "{} of the paths shown leave out their middle objects.",
                self.paths_cut
            ));
        }
        (!note.is_empty()).then(|| note.join(" "))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellValue {
    Id(u64),
    Str(String),
    Int(i64),
    Bool(bool),
    Null,
    /// A part of a whole, both kept as they are.
    Share(u64, u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryError {
    FeatureUnavailableInOverviewMode { feature: String, hint: String },
    NotImplemented(String),
    Unsupported(String),
}

impl QueryError {
    pub fn feature_unavailable_in_overview_mode(
        feature: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self::FeatureUnavailableInOverviewMode {
            feature: feature.into(),
            hint: hint.into(),
        }
    }
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QueryError::FeatureUnavailableInOverviewMode { feature, .. } => {
                write!(f, "'{feature}' is a deep-mode-only OQL feature.")
            }
            QueryError::NotImplemented(detail) => {
                write!(f, "Operation not yet implemented: {detail}")
            }
            QueryError::Unsupported(detail) => {
                write!(f, "Unsupported operation: {detail}")
            }
        }
    }
}

impl std::error::Error for QueryError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryParseError {
    message: String,
}

impl QueryParseError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for QueryParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for QueryParseError {}
