use super::oql_eval::{key, matches_class_pattern, walk_query, Eval, Shared, Val};
use super::types::{
    Attribute, CellValue, ClassPattern, Expr, Function, InList, Query, QueryError, QueryResult,
    QueryStatement, SelectItem, SelectKind, Source, TraversalFunction,
    MAX_MULTI_CLASS_FROM_LIST_SIZE,
};
use crate::snapshot::Snapshot;
use crate::{
    graph::{retained::retained_set, DominatorTree, VIRTUAL_ROOT_ID},
    hprof::DUMP_UNAVAILABLE,
    hprof::{ClassId, ObjectId},
    operation::{quiet, stop_asked, until_stopped, walk, OperationPhase, Progress},
};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::{Arc, OnceLock};

/// Bounded-walk-with-cycle-guard depth for `dominators(...)` chain
/// resolution. Dominator chains cannot cycle by construction (the dominator
/// tree is a tree), but the bound costs nothing.
const DOMINATOR_CHAIN_MAX_DEPTH: usize = 64;

/// Cell text a result with a `@gcRootPath` column may hold before it stops
/// taking rows.
const PATH_RESULT_BYTES: usize = 6 * 1024 * 1024;

const DOMINATORS_OVERVIEW_HINT: &str =
    "re-run with --mode deep; dominators(...) requires a deep-mode dominator tree.";
const RETAINED_SIZE_OVERVIEW_HINT: &str =
    "re-run with --mode deep or use @shallowSize for a per-object approximation.";

/// What a run of a statement was asked for.
struct Derived<'a> {
    /// Rows to make; the rest are only counted.
    max_rows: usize,
    /// No dominator tree will ever be there: queries needing one are refused.
    overview: bool,
    shared: Shared<'a>,
}

impl<'a> Derived<'a> {
    fn new(dominator: Option<&'a DominatorTree>) -> Self {
        Self {
            max_rows: usize::MAX,
            overview: dominator.is_none(),
            shared: Shared {
                full_paths: false,
                dominator,
                gc_root_paths: OnceLock::new(),
            },
        }
    }
}

/// Runs a query. A result holding `@gcRootPath` is kept to a usable size: long
/// paths are written as their two ends and rows stop at a total size.
pub fn execute_query(
    query: &Query,
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
) -> Result<QueryResult, QueryError> {
    execute(query, graph, &Derived::new(dominator))
}

/// Like [`execute_query`], with every path and row written whole.
pub fn execute_query_with_full_paths(
    query: &Query,
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
) -> Result<QueryResult, QueryError> {
    let mut derived = Derived::new(dominator);
    derived.shared.full_paths = true;
    execute(query, graph, &derived)
}

/// What in `query` reads the dominator tree, and what to say without one.
fn needs_dominators(query: &Query) -> Option<(&'static str, &'static str)> {
    let mut needed = matches!(
        query.from.source,
        Source::Traversal(TraversalFunction::Dominators(_))
    )
    .then_some(("dominators(...)", DOMINATORS_OVERVIEW_HINT));
    walk_query(query, &mut |inner, expr| {
        if matches!(expr, Expr::Attribute(_, Attribute::RetainedSize)) {
            needed = Some(("@retainedSize", RETAINED_SIZE_OVERVIEW_HINT));
        }
        if matches!(
            inner.from.source,
            Source::Traversal(TraversalFunction::Dominators(_))
        ) {
            needed = Some(("dominators(...)", DOMINATORS_OVERVIEW_HINT));
        }
    });
    needed
}

/// Whether `query` reads field values or array contents.
fn reads_values(query: &Query) -> bool {
    let mut reads = false;
    walk_query(query, &mut |inner, expr| {
        let alias = inner.from.alias.as_deref();
        let this = |expr: &Expr| match expr {
            Expr::This => true,
            Expr::Name(name) => Some(name.as_str()) == alias,
            _ => false,
        };
        reads |= match expr {
            Expr::Name(_) => !this(expr),
            Expr::Field(..) | Expr::Index(..) | Expr::Slice(..) => true,
            Expr::Attribute(_, Attribute::ToString) | Expr::Call(Function::ToString, _) => true,
            Expr::Matches(of, ..) | Expr::Contains(of, _) => this(of),
            _ => false,
        };
    });
    reads
}

fn check(query: &Query, graph: &impl Snapshot, derived: &Derived) -> Result<(), QueryError> {
    if derived.overview {
        if let Some((feature, hint)) = needs_dominators(query) {
            return Err(QueryError::feature_unavailable_in_overview_mode(
                feature, hint,
            ));
        }
    }
    if reads_values(query) && !graph.values_available() {
        return Err(QueryError::Unsupported(DUMP_UNAVAILABLE.to_string()));
    }
    Ok(())
}

/// The evaluator of `query`'s expressions, its `IN (SELECT ...)` run.
fn evaluator<'a, G: Snapshot>(
    query: &'a Query,
    graph: &'a G,
    derived: &'a Derived<'a>,
) -> Result<Eval<'a, G>, QueryError> {
    let mut inside = Vec::new();
    let mut collect = |expr: &'a Expr| {
        if let Expr::In(_, InList::Query(inner), _) = expr {
            inside.push(inner);
        }
    };
    walk_query(query, &mut |of, expr| {
        // A sub-select's own sub-selects are run when it is.
        if std::ptr::eq(of, query) {
            collect(expr);
        }
    });
    let mut subqueries = HashMap::new();
    for inner in inside {
        subqueries.insert(key(inner), values_of(inner, graph, derived)?);
    }
    Ok(Eval {
        graph,
        shared: &derived.shared,
        alias: query.from.alias.as_deref(),
        subqueries: Arc::new(subqueries),
    })
}

/// The values an `IN (SELECT ...)` compares with.
fn values_of(
    query: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
) -> Result<Vec<Val>, QueryError> {
    check(query, graph, derived)?;
    match &query.select.kind {
        SelectKind::Items(items) if items.len() == 1 => {
            let eval = evaluator(query, graph, derived)?;
            let ids = matched(query, graph, &eval, derived)?;
            let limit = query.limit.unwrap_or(usize::MAX);
            Ok(ids
                .into_iter()
                .take(limit)
                .map(|id| eval.value(&items[0].expr, Some(id)))
                .collect())
        }
        _ => Ok(objects_of(query, graph, derived)?
            .into_iter()
            .take(query.limit.unwrap_or(usize::MAX))
            .map(Val::Object)
            .collect()),
    }
}

/// The objects `query` gives, before its `LIMIT`.
fn objects_of(
    query: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
) -> Result<Vec<ObjectId>, QueryError> {
    check(query, graph, derived)?;
    let eval = evaluator(query, graph, derived)?;
    let matched = matched(query, graph, &eval, derived)?;
    let mut ids = match &query.select.kind {
        SelectKind::All => matched,
        SelectKind::Objects(expr) => targets(expr, matched, &eval)?,
        SelectKind::Items(items) if items.len() == 1 => targets(&items[0].expr, matched, &eval)?,
        SelectKind::Items(_) => {
            return Err(QueryError::Unsupported(
                "a sub-select that gives objects selects * or one item".into(),
            ))
        }
    };
    if query.select.distinct {
        let mut seen = HashSet::with_capacity(ids.len());
        ids.retain(|id| seen.insert(*id));
    }
    if query.select.retained_set {
        let mut numbers: Vec<u32> = ids.iter().filter_map(|&id| graph.number_of(id)).collect();
        numbers.sort_unstable();
        numbers.dedup();
        let all = graph.object_ids();
        ids = retained_set(graph, &numbers)
            .into_iter()
            .map(|number| all.0[number as usize])
            .collect();
    }
    Ok(ids)
}

/// The objects `expr` gives for each of `ids`: `SELECT OBJECTS expr`. Nulls
/// and references to objects the dump does not hold give nothing.
fn targets(
    expr: &Expr,
    ids: Vec<ObjectId>,
    eval: &Eval<'_, impl Snapshot>,
) -> Result<Vec<ObjectId>, QueryError> {
    fn add(value: Val, graph: &impl Snapshot, found: &mut Vec<ObjectId>) -> bool {
        match value {
            Val::Null => true,
            Val::Object(id) => {
                if graph.object(id).is_some() {
                    found.push(id);
                }
                true
            }
            Val::List(items) => items.into_iter().all(|item| add(item, graph, found)),
            _ => false,
        }
    }
    let mut found = Vec::with_capacity(ids.len());
    for id in walk(OperationPhase::Rendering, "rows", ids.into_iter()) {
        let value = eval.value(expr, Some(id));
        if matches!(value, Val::Null) {
            missing_field(expr, id, eval)?;
        }
        if !add(value, eval.graph, &mut found) {
            return Err(QueryError::Unsupported(
                "OBJECTS needs an expression that gives objects, not values".into(),
            ));
        }
    }
    Ok(found)
}

/// Says which field of the path `expr` the class does not have, so that a
/// mistyped name is not answered with no objects.
fn missing_field(
    expr: &Expr,
    id: ObjectId,
    eval: &Eval<'_, impl Snapshot>,
) -> Result<(), QueryError> {
    let (owner, name) = match expr {
        Expr::Name(name) if !eval.is_this(expr) => (Some(id), name),
        Expr::Field(base, name) => {
            missing_field(base, id, eval)?;
            match eval.value(base, Some(id)) {
                Val::Object(owner) => (Some(owner), name),
                _ => (None, name),
            }
        }
        _ => return Ok(()),
    };
    let graph = eval.graph;
    let Some(owner) = owner.filter(|&owner| graph.class(owner).is_none()) else {
        return Ok(());
    };
    let Some(object) = graph.object(owner) else {
        return Ok(());
    };
    let mut class_id = object.class_id();
    for _ in 0..1000 {
        let Some(class) = graph.class(class_id) else {
            break;
        };
        let has = |field: &crate::hprof::FieldDescriptor| field.name.as_deref() == Some(name);
        if class.instance_fields.iter().any(has) {
            return Ok(());
        }
        class_id = class.super_class_id;
    }
    let class_name = graph.class_name(object.class_id()).unwrap_or("<unknown>");
    Err(QueryError::Unsupported(format!(
        "OBJECTS field '{name}' does not exist on class '{class_name}'"
    )))
}

/// The objects of `query`'s `FROM` that its `WHERE` keeps: in address order,
/// or in the order a sub-select or a list gives them.
fn matched<G: Snapshot>(
    query: &Query,
    graph: &G,
    eval: &Eval<'_, G>,
    derived: &Derived,
) -> Result<Vec<ObjectId>, QueryError> {
    let keep = |id: ObjectId| {
        query
            .filter
            .as_ref()
            .is_none_or(|filter| eval.holds(filter, Some(id)))
    };
    let candidates = match &query.from.source {
        Source::Classes(patterns) => {
            if patterns.len() > MAX_MULTI_CLASS_FROM_LIST_SIZE {
                return Err(QueryError::Unsupported(format!(
                    "multi-class FROM list exceeds limit of {MAX_MULTI_CLASS_FROM_LIST_SIZE} class patterns"
                )));
            }
            return Ok(of_classes(query, graph, patterns, keep));
        }
        Source::Traversal(traversal) => {
            let mut ids = resolve_traversal(*traversal, graph, eval.shared.dominator);
            ids.sort_unstable();
            ids
        }
        Source::Query(inner) => objects_of(inner, graph, derived).map(|mut ids| {
            ids.truncate(inner.limit.unwrap_or(usize::MAX));
            ids
        })?,
        Source::Objects(objects) => {
            let mut ids = Vec::new();
            for expr in objects {
                let value = eval.value(expr, None);
                let items = match value {
                    Val::List(items) => items,
                    value => vec![value],
                };
                for item in items {
                    let id = match item {
                        Val::Object(id) | Val::Address(id) => Some(id),
                        Val::Int(address) => u64::try_from(address).ok(),
                        _ => None,
                    };
                    let Some(id) = id.filter(|&id| graph.object(id).is_some()) else {
                        return Err(QueryError::Unsupported(
                            "FROM names no object of the dump".into(),
                        ));
                    };
                    ids.push(id);
                }
            }
            ids
        }
    };
    Ok(until_stopped(candidates.into_iter())
        // A reference to an object the dump does not hold is left out.
        .filter(|&id| graph.object(id).is_some() && keep(id))
        .collect())
}

fn of_classes(
    query: &Query,
    graph: &impl Snapshot,
    patterns: &[ClassPattern],
    keep: impl Fn(ObjectId) -> bool,
) -> Vec<ObjectId> {
    // Whether a class matches is worked out once for each class, not once for
    // each of its objects.
    let mut matching: HashMap<ClassId, bool> = HashMap::new();
    let mut ids = Vec::new();

    let mut progress = Progress::new(OperationPhase::Analyzing, "objects", graph.object_count());
    // Only the class of each object is read, not the whole object.
    let all = graph.object_ids();
    for (number, &id) in until_stopped(all.0.iter().enumerate()) {
        progress.step();
        let class_id = graph.class_of(number as u32);
        let fits = *matching.entry(class_id).or_insert_with(|| {
            patterns.iter().any(|pattern| {
                matches_class_pattern(graph, class_id, pattern, query.from.instanceof)
            })
        });
        if fits && keep(id) {
            ids.push(id);
        }
    }
    progress.finish();

    ids
}

/// The objects of an `outbounds(id)` / `inbounds(id)` / `dominators(id)`
/// `FROM`; none for an id without an object.
fn resolve_traversal(
    traversal: TraversalFunction,
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
) -> Vec<ObjectId> {
    match traversal {
        TraversalFunction::Outbounds(id) => graph.outbounds(id),
        TraversalFunction::Inbounds(id) => graph.inbounds(id),
        // `check` refuses this without a tree.
        TraversalFunction::Dominators(id) => {
            dominator.map_or_else(Vec::new, |tree| dominator_chain(tree, id))
        }
    }
}

/// The immediate dominators of `object_id`, nearest first, without the
/// virtual root.
fn dominator_chain(dominator: &DominatorTree, object_id: ObjectId) -> Vec<ObjectId> {
    let mut chain = Vec::new();
    let mut current = object_id;
    while chain.len() < DOMINATOR_CHAIN_MAX_DEPTH {
        let Some(next) = dominator.immediate_dominator(current) else {
            break;
        };
        if next == VIRTUAL_ROOT_ID || next == object_id || chain.contains(&next) {
            break;
        }
        chain.push(next);
        current = next;
    }
    chain
}

/// The columns of `SELECT *`.
fn object_columns() -> Vec<String> {
    vec!["@objectId".into(), "@className".into()]
}

fn object_row(graph: &impl Snapshot, id: ObjectId) -> Vec<CellValue> {
    let name = graph
        .object(id)
        .map(|object| graph.class_name(object.class_id()).unwrap_or("<unknown>"));
    vec![
        CellValue::Id(id),
        name.map_or(CellValue::Null, |name| CellValue::Str(name.to_string())),
    ]
}

/// The row of one match, and whether a path in it was cut.
fn project_row(
    items: Option<&[SelectItem]>,
    eval: &Eval<'_, impl Snapshot>,
    id: ObjectId,
) -> (Vec<CellValue>, bool) {
    let Some(items) = items else {
        return (object_row(eval.graph, id), false);
    };
    let mut cut = false;
    let row = items
        .iter()
        .map(|item| {
            let value = eval.value(&item.expr, Some(id));
            cut |= matches!(value, Val::CutPath(_));
            eval.cell(value, eval.is_this(&item.expr))
        })
        .collect();
    (row, cut)
}

fn reads_paths(items: &[SelectItem]) -> bool {
    fn is_path(expr: &Expr) -> bool {
        match expr {
            Expr::Attribute(_, Attribute::GcRootPath) => true,
            Expr::Call(_, of) => is_path(of),
            _ => false,
        }
    }
    items.iter().any(|item| is_path(&item.expr))
}

fn execute(
    query: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
) -> Result<QueryResult, QueryError> {
    match &query.select.kind {
        SelectKind::Items(items) if !query.select.retained_set => {
            check(query, graph, derived)?;
            table(query, items, graph, derived)
        }
        _ => {
            let ids = objects_of(query, graph, derived)?;
            Ok(object_list(ids, query.limit, graph, derived))
        }
    }
}

/// `ids` as `SELECT *` shows them.
fn object_list(
    ids: Vec<ObjectId>,
    limit: Option<usize>,
    graph: &impl Snapshot,
    derived: &Derived,
) -> QueryResult {
    let total_matched = ids.len().min(limit.unwrap_or(usize::MAX));
    let shown = ids.iter().take(total_matched.min(derived.max_rows));
    let rows: Vec<_> = walk(OperationPhase::Rendering, "rows", shown)
        .map(|&id| object_row(graph, id))
        .collect();
    QueryResult {
        columns: object_columns(),
        truncated: rows.len() < total_matched || ids.len() > total_matched,
        rows,
        total_matched,
        paths_cut: 0,
    }
}

/// A select list: one row for each match.
fn table(
    query: &Query,
    items: &[SelectItem],
    graph: &impl Snapshot,
    derived: &Derived,
) -> Result<QueryResult, QueryError> {
    let eval = evaluator(query, graph, derived)?;
    let mut ids = matched(query, graph, &eval, derived)?;
    let mut all = ids.len();
    if query.select.distinct {
        let mut seen = HashSet::new();
        ids.retain(|&id| {
            let values: Vec<Val> = items
                .iter()
                .map(|item| eval.value(&item.expr, Some(id)))
                .collect();
            seen.insert(format!("{values:?}"))
        });
        all = ids.len();
    }
    ids.truncate(query.limit.unwrap_or(all));

    let budget = (!derived.shared.full_paths && reads_paths(items)).then_some(PATH_RESULT_BYTES);
    let total_matched = ids.len();
    let mut rows = Vec::new();
    let (mut bytes, mut paths_cut) = (0, 0);
    let shown = ids.into_iter().take(derived.max_rows);
    for id in walk(OperationPhase::Rendering, "rows", shown) {
        let (row, cut) = project_row(Some(items), &eval, id);
        if let Some(budget) = budget {
            bytes += row
                .iter()
                .map(|cell| match cell {
                    CellValue::Str(text) => text.len(),
                    _ => 16,
                })
                .sum::<usize>();
            if bytes > budget {
                break;
            }
        }
        paths_cut += usize::from(cut);
        rows.push(row);
    }

    Ok(QueryResult {
        columns: items.iter().map(|item| item.name.clone()).collect(),
        truncated: rows.len() < total_matched || all > total_matched,
        rows,
        total_matched,
        paths_cut,
    })
}

/// Runs a statement: one query, or several joined by `UNION`.
pub fn execute_query_statement(
    statement: &QueryStatement,
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
) -> Result<QueryResult, QueryError> {
    execute_statement(statement, graph, &Derived::new(dominator))
}

/// `UNION` puts the results one after another, keeping duplicates. Object
/// lists make one object list; tables must have as many columns each.
fn execute_statement(
    statement: &QueryStatement,
    graph: &impl Snapshot,
    derived: &Derived,
) -> Result<QueryResult, QueryError> {
    let queries = match statement {
        QueryStatement::Single(query) => return execute(query, graph, derived),
        QueryStatement::Union(queries) => queries,
    };
    let objects = |query: &Query| !matches!(query.select.kind, SelectKind::Items(_));
    let scans = quiet();
    if queries.iter().all(objects) {
        let mut ids = Vec::new();
        for query in queries {
            let mut some = objects_of(query, graph, derived)?;
            some.truncate(query.limit.unwrap_or(usize::MAX));
            ids.append(&mut some);
        }
        drop(scans);
        return Ok(object_list(ids, None, graph, derived));
    }
    let mut whole: Option<QueryResult> = None;
    for query in queries {
        let mut next = execute(query, graph, derived)?;
        let Some(result) = &mut whole else {
            whole = Some(next);
            continue;
        };
        if next.columns.len() != result.columns.len() {
            return Err(QueryError::Unsupported(
                "the queries of a UNION must have as many columns each".into(),
            ));
        }
        result
            .rows
            .truncate(derived.max_rows.min(result.rows.len()));
        next.rows.truncate(derived.max_rows - result.rows.len());
        result.rows.append(&mut next.rows);
        result.total_matched += next.total_matched;
        result.paths_cut += next.paths_cut;
        result.truncated |= next.truncated || result.rows.len() < result.total_matched;
    }
    Ok(whole.expect("a UNION has queries"))
}

/// Like [`execute_query_statement`], making only the first `max_rows` rows.
/// `total_matched` still counts them all. For a caller that answers in one
/// reply.
pub fn execute_query_capped(
    statement: &QueryStatement,
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
    max_rows: usize,
) -> Result<QueryResult, QueryError> {
    let mut derived = Derived::new(dominator);
    derived.max_rows = max_rows;
    execute_statement(statement, graph, &derived)
}

/// [`execute_query_capped`] for a heap whose dominator tree is not built yet:
/// `build` is called only for a query that reads the tree.
pub fn execute_query_building<E: From<QueryError>>(
    statement: &QueryStatement,
    graph: &impl Snapshot,
    max_rows: usize,
    build: impl FnOnce() -> Result<DominatorTree, E>,
) -> Result<QueryResult, E> {
    let needed = match statement {
        QueryStatement::Single(query) => needs_dominators(query).is_some(),
        QueryStatement::Union(queries) => queries.iter().any(|q| needs_dominators(q).is_some()),
    };
    let dominator = needed.then(build).transpose()?;
    let mut derived = Derived::new(dominator.as_ref());
    derived.overview = false;
    derived.max_rows = max_rows;
    Ok(execute_statement(statement, graph, &derived)?)
}

/// Rows each thread makes before the next ones are asked for.
const ROWS_PER_THREAD: usize = 16 * 1024;
/// The same for rows holding a whole GC root path, which can be megabytes each.
const PATH_ROWS_PER_THREAD: usize = 8;

/// What [`answer_query`] gives.
pub enum Answer<'a, G> {
    /// A result whose rows are made when they are written.
    Rows(Rows<'a, G>),
    /// A result that had to be made whole: `OBJECTS`, `DISTINCT` and `UNION`,
    /// whose count needs every row, and a cut `@gcRootPath`, whose rows stop
    /// at a total size.
    Whole(QueryResult),
}

/// Like [`execute_query_statement`], for a caller that writes the rows out: a
/// result of millions of rows is not held in memory.
pub fn answer_query<'a, G: Snapshot + Sync>(
    statement: &'a QueryStatement,
    graph: &'a G,
    dominator: Option<&'a DominatorTree>,
    full_paths: bool,
) -> Result<Answer<'a, G>, QueryError> {
    let mut derived = Derived::new(dominator);
    derived.shared.full_paths = full_paths;
    let whole = |derived: &Derived| execute_statement(statement, graph, derived).map(Answer::Whole);
    let QueryStatement::Single(query) = statement else {
        return whole(&derived);
    };
    let items = match &query.select.kind {
        SelectKind::All => None,
        SelectKind::Items(items) if full_paths || !reads_paths(items) => Some(items.as_slice()),
        _ => return whole(&derived),
    };
    if query.select.distinct || query.select.retained_set {
        return whole(&derived);
    }

    check(query, graph, &derived)?;
    let (mut ids, subqueries) = {
        let eval = evaluator(query, graph, &derived)?;
        let ids = matched(query, graph, &eval, &derived)?;
        (ids, eval.subqueries.clone())
    };
    let all = ids.len();
    ids.truncate(query.limit.unwrap_or(all));
    Ok(Answer::Rows(Rows {
        columns: items.map_or_else(object_columns, |items| {
            items.iter().map(|item| item.name.clone()).collect()
        }),
        truncated: ids.len() < all,
        ids,
        items,
        alias: query.from.alias.as_deref(),
        subqueries,
        graph,
        derived,
    }))
}

/// The rows of a query, not yet made.
pub struct Rows<'a, G> {
    pub columns: Vec<String>,
    /// Whether the query's `LIMIT` left rows out.
    pub truncated: bool,
    ids: Vec<ObjectId>,
    /// `None` for `SELECT *`.
    items: Option<&'a [SelectItem]>,
    alias: Option<&'a str>,
    subqueries: Arc<HashMap<usize, Vec<Val>>>,
    graph: &'a G,
    derived: Derived<'a>,
}

impl<G: Snapshot + Sync> Rows<'_, G> {
    pub fn count(&self) -> usize {
        self.ids.len()
    }

    /// Makes the rows, several threads at once, and writes them to `out` in
    /// order. `encode` adds the bytes of one row. Stops early on a cancel.
    pub fn write(
        &self,
        out: &mut impl Write,
        encode: impl Fn(&[CellValue], &mut Vec<u8>) + Sync,
    ) -> std::io::Result<()> {
        let eval = Eval {
            graph: self.graph,
            shared: &self.derived.shared,
            alias: self.alias,
            subqueries: self.subqueries.clone(),
        };
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let mut buffers = vec![Vec::new(); threads];
        let mut progress = Progress::new(OperationPhase::Rendering, "rows", self.ids.len());
        let per_thread = if self.items.is_some_and(reads_paths) {
            PATH_ROWS_PER_THREAD
        } else {
            ROWS_PER_THREAD
        };
        for batch in self.ids.chunks(threads * per_thread) {
            if stop_asked() {
                break;
            }
            std::thread::scope(|scope| {
                for (ids, buffer) in batch.chunks(per_thread).zip(&mut buffers) {
                    let (encode, eval) = (&encode, &eval);
                    scope.spawn(move || {
                        for &id in ids {
                            let (row, _) = project_row(self.items, eval, id);
                            encode(&row, buffer);
                        }
                    });
                }
            });
            for buffer in &mut buffers {
                out.write_all(buffer)?;
                buffer.clear();
            }
            batch.iter().for_each(|_| progress.step());
        }
        progress.finish();
        Ok(())
    }
}
